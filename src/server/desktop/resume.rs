//! Resume: reserve the activation nonce, spawn the saved session once, and cache the reply.
use crate::server::desktop::*;

pub(super) fn resume(
    shared: &Shared,
    id: u64,
    request_id: u64,
    daemon_epoch: String,
    session_key: String,
    activation_nonce: u64,
    new_tab: bool,
) -> Result<GridServerMessage, GridError> {
    if activation_nonce == 0
        || session_key.is_empty()
        || session_key.len() > SESSION_KEY_BYTES
        || session_key.chars().any(char::is_control)
    {
        return Err(GridError::InvalidRequest);
    }
    let (workspace, original_pane, limits) = {
        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if daemon_epoch != state.events.epoch() {
            return Err(GridError::WrongEpoch);
        }
        let client = state
            .desktop
            .clients
            .get(&id)
            .ok_or(GridError::StaleTarget)?;
        if !client.capabilities.iter().any(|value| value == "resume") {
            return Err(GridError::UnsupportedCapability);
        }
        if let Some(receipt) = state.desktop.resume_receipts.get(&activation_nonce) {
            if receipt.key != session_key || receipt.new_tab != new_tab {
                return Err(GridError::InvalidRequest);
            }
            let mut response = receipt.reply.clone().unwrap_or(GridReply {
                request_id,
                view_revision: state.desktop.view_revision,
                workspace_id: Some(receipt.workspace as u64),
                pane_id: None,
                status: DeliveryStatus::DeliveryUncertain,
                error: None,
            });
            response.request_id = request_id;
            return Ok(GridServerMessage::Reply(response));
        }
        if client.composition.is_some() {
            return Err(GridError::StaleTarget);
        }
        if state.desktop.resume_receipts.len() >= RESUME_RECEIPTS {
            return Err(GridError::LimitExceeded);
        }
        let workspace = client.workspace;
        let limits = client.limits.clone();
        let si = state
            .sessions
            .iter()
            .position(|s| s.id == workspace)
            .ok_or(GridError::StaleTarget)?;
        let pane = state.active_pane(si);
        if !state.panes.contains_key(&pane) {
            return Err(GridError::StaleTarget);
        }
        state.desktop.clients.get_mut(&id).unwrap().focus.last_input = Some(Instant::now());
        // Reserve before any filesystem work or spawn. Entries survive disconnect
        // and are never evicted during this event-journal daemon epoch.
        state.desktop.resume_receipts.insert(
            activation_nonce,
            ResumeReceipt {
                key: session_key.clone(),
                new_tab,
                workspace,
                reply: None,
            },
        );
        (workspace, pane, limits)
    };
    // Explicit, lazy, bounded service call outside the multiplexer lock. The
    // plan contains verified native paths and inert OS arguments, never a command.
    let prepared = prepare_plan(&session_key, &limits);
    let _plugin_paths = prepared
        .as_ref()
        .ok()
        .map(|_| crate::server::plugin_paths::prepare());
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    let outcome = (|| {
        if daemon_epoch != state.events.epoch() {
            return Err(GridError::WrongEpoch);
        }
        let client = state
            .desktop
            .clients
            .get(&id)
            .ok_or(GridError::StaleTarget)?;
        if client.closed.load(Ordering::Acquire)
            || client.workspace != workspace
            || client.composition.is_some()
        {
            return Err(GridError::StaleTarget);
        }
        let si = state
            .sessions
            .iter()
            .position(|s| s.id == workspace)
            .ok_or(GridError::StaleTarget)?;
        let (argv, cwd) = prepared?;
        let pane = if new_tab {
            if state
                .sessions
                .iter()
                .map(|s| s.windows.len())
                .sum::<usize>()
                >= METADATA_ITEMS
            {
                return Err(GridError::LimitExceeded);
            }
            state
                .new_tab(
                    shared,
                    si,
                    None,
                    Some(cwd),
                    crate::server::Launch {
                        shell: Some(argv),
                        ..Default::default()
                    },
                    true,
                )
                .map_err(|_| GridError::SpawnFailed)?;
            state.active_pane(si)
        } else {
            let (target_si, wi) = state.locate(original_pane).ok_or(GridError::StaleTarget)?;
            if target_si != si || !state.panes.contains_key(&original_pane) {
                return Err(GridError::StaleTarget);
            }
            if state.sessions[si].windows[wi].panes().len() >= usize::from(limits.max_panes) {
                return Err(GridError::LimitExceeded);
            }
            state
                .split_pane(
                    shared,
                    original_pane,
                    crate::layout::Dir::H,
                    crate::server::SplitOptions {
                        cwd: Some(cwd),
                        focus: true,
                        shell: Some(argv),
                        // The history index reads the default tool homes only, so the saved
                        // conversation resumes under the default login, not the pane's account.
                        no_account: true,
                        ..Default::default()
                    },
                )
                .map_err(|_| GridError::SpawnFailed)?
        };
        state.mark_dirty();
        state.desktop.invalidate();
        Ok(pane)
    })();
    let response = match outcome {
        Ok(pane) => reply(&state, id, request_id, Some(pane as u64), None),
        Err(error) => {
            let mut response = reply(&state, id, request_id, None, Some(error));
            // Conservatively retain possible OS-side delivery on an error after
            // entering the spawn boundary. The consumed nonce is never replayed.
            if error == GridError::SpawnFailed {
                response.status = DeliveryStatus::DeliveryUncertain;
            }
            response
        }
    };
    if let Some(receipt) = state.desktop.resume_receipts.get_mut(&activation_nonce) {
        receipt.reply = Some(response.clone());
    }
    Ok(GridServerMessage::Reply(response))
}

fn prepare_plan(
    session_key: &str,
    limits: &GridLimits,
) -> Result<(Vec<String>, String), GridError> {
    crate::desktop_sessions::prepare_default(session_key)
        .map_err(|_| GridError::ResumeUnavailable)
        .and_then(|plan| {
            let program = plan
                .program
                .into_os_string()
                .into_string()
                .map_err(|_| GridError::ResumeUnavailable)?;
            let cwd = plan
                .cwd
                .into_os_string()
                .into_string()
                .map_err(|_| GridError::ResumeUnavailable)?;
            if plan.args.len() > 64 {
                return Err(GridError::LimitExceeded);
            }
            let mut argv = Vec::with_capacity(plan.args.len() + 1);
            argv.push(program);
            for argument in plan.args {
                argv.push(
                    argument
                        .into_string()
                        .map_err(|_| GridError::ResumeUnavailable)?,
                );
            }
            let bytes = argv
                .iter()
                .try_fold(cwd.len(), |bytes, argument| {
                    bytes.checked_add(argument.len())
                })
                .ok_or(GridError::LimitExceeded)?;
            if bytes > limits.max_text_bytes as usize
                || cwd.contains('\0')
                || argv.iter().any(|argument| argument.contains('\0'))
            {
                return Err(GridError::ResumeUnavailable);
            }
            Ok((argv, cwd))
        })
}
