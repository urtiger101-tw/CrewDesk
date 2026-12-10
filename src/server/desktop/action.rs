//! One client request, from the lock and capability gate to the reply. Domain handlers
//! live in the submodules; this file routes, guards and builds the reply.
use crate::commands::Cmd;
use crate::server::desktop::controls::controls;
use crate::server::desktop::resume::resume;
use crate::server::desktop::target::{capability, request_id, validate_target};
use crate::server::desktop::*;

mod control;
mod history;
mod input;
mod pane;
mod tab;
mod view;
mod workspace;

pub(super) fn action(
    shared: &Shared,
    id: u64,
    message: GridClientMessage,
) -> Result<GridServerMessage, GridError> {
    if let GridClientMessage::Resume {
        request_id,
        daemon_epoch,
        session_key,
        activation_nonce,
        new_tab,
    } = message
    {
        return resume(
            shared,
            id,
            request_id,
            daemon_epoch,
            session_key,
            activation_nonce,
            new_tab,
        );
    }
    let request = request_id(&message);
    let creates = creates_pane(shared, &message)?;
    let _plugin_paths = creates.then(crate::server::plugin_paths::prepare);
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    let client = state
        .desktop
        .clients
        .get(&id)
        .ok_or(GridError::StaleTarget)?;
    if !client
        .capabilities
        .iter()
        .any(|c| c == capability(&message))
    {
        return Err(GridError::UnsupportedCapability);
    }
    let limits = client.limits.clone();
    let mut configured = configured_control(&state, client, id, &message)?;
    let mut target_pane = None;
    if let Some((pane, sequence, bytes)) =
        input::input_request(&state, id, &message, &limits, &configured)?
    {
        return input::submit(state, id, request, &message, pane, sequence, bytes);
    }
    match message {
        GridClientMessage::Composition { target, active, .. } => {
            target_pane = view::composition(&mut state, id, target, active)?;
        }
        GridClientMessage::SelectPane { target, .. } => {
            target_pane = view::select_pane(&mut state, id, target)?;
        }
        GridClientMessage::SelectTab {
            daemon_epoch,
            tab_id,
            ..
        } => {
            target_pane = view::select_tab(&mut state, id, daemon_epoch, tab_id)?;
        }
        GridClientMessage::SelectWorkspace {
            daemon_epoch,
            workspace_id,
            ..
        } => {
            workspace::select(&mut state, id, daemon_epoch, workspace_id)?;
        }
        GridClientMessage::ResizeViewport {
            daemon_epoch,
            viewport,
            foreground,
            ..
        } => {
            view::resize_viewport(&mut state, id, &limits, daemon_epoch, viewport, foreground)?;
        }
        GridClientMessage::SetScroll {
            target,
            offset_from_live_rows,
            ..
        } => {
            target_pane = view::set_scroll(&mut state, id, target, offset_from_live_rows)?;
        }
        GridClientMessage::HistoryPage {
            target,
            history_epoch,
            offset_from_live_rows,
            count,
            ..
        } => {
            return history::history_page(
                state,
                id,
                request,
                &limits,
                history::HistoryQuery {
                    target,
                    history_epoch,
                    offset_from_live_rows,
                    count,
                },
            );
        }
        GridClientMessage::Action {
            daemon_epoch,
            action,
            ..
        } => {
            target_pane = domain_action(
                shared,
                &mut state,
                id,
                &limits,
                configured.take(),
                daemon_epoch,
                action,
            )?;
        }
        GridClientMessage::QuitAll {
            expected_epoch,
            explicit_confirmation,
            ..
        } => {
            view::quit_all(&state, expected_epoch, explicit_confirmation)?;
        }
        _ => return Err(GridError::UnexpectedMessage),
    }
    state.desktop.clients.get_mut(&id).unwrap().focus.last_input = Some(Instant::now());
    state.mark_dirty();
    state.desktop.invalidate();
    Ok(GridServerMessage::Reply(reply(
        &state,
        id,
        request,
        target_pane,
        None,
    )))
}

/// Whether the request creates a pane or tab, so plugin paths are prepared first.
/// A confirmed control counts only when its configured command creates one.
fn creates_pane(shared: &Shared, message: &GridClientMessage) -> Result<bool, GridError> {
    let creates = matches!(
        message,
        GridClientMessage::Action {
            action: GridAction::NewPane { .. } | GridAction::NewTab { .. },
            ..
        }
    );
    let creates = creates
        || if let GridClientMessage::Action {
            action:
                GridAction::InvokeControl {
                    id: control_id,
                    revision,
                    ..
                },
            ..
        } = message
        {
            let state = shared.lock().unwrap_or_else(|e| e.into_inner());
            let (model, commands) = controls(&state)?;
            model.revision == *revision
                && matches!(
                    commands.get(control_id),
                    Some(
                        crate::commands::Cmd::SplitWindow { .. }
                            | crate::commands::Cmd::NewWindow { .. }
                    )
                )
        } else {
            false
        };
    Ok(creates)
}

/// Run one GridAction after the epoch and composition gates. Each variant is handled
/// by its domain module.
fn domain_action(
    shared: &Shared,
    state: &mut State,
    id: u64,
    limits: &GridLimits,
    configured: Option<(usize, Cmd)>,
    daemon_epoch: String,
    action: GridAction,
) -> Result<Option<u64>, GridError> {
    if daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    if state.desktop.clients[&id].composition.is_some()
        && !matches!(action, GridAction::SetAutoFocus { .. })
    {
        return Err(GridError::StaleTarget);
    }
    Ok(match action {
        GridAction::NewPane {
            pane_id,
            profile,
            account,
        } => pane::new_pane(shared, state, id, limits, pane_id, profile, account)?,
        GridAction::NewTab {
            workspace_id,
            profile,
            account,
        } => tab::new_tab(shared, state, id, workspace_id, profile, account)?,
        GridAction::Layout { pane_id, name } => pane::layout(state, id, pane_id, name)?,
        GridAction::SetAutoFocus { pane_id, enabled } => {
            pane::set_auto_focus(state, id, pane_id, enabled)?
        }
        GridAction::SetCopyBuffer { text } => {
            view::set_copy_buffer(state, limits, text)?;
            None
        }
        GridAction::RenameTab { tab_id, name } => tab::rename_tab(state, id, tab_id, name)?,
        GridAction::RenameWorkspace { workspace_id, name } => {
            workspace::rename(state, id, workspace_id, name)?
        }
        GridAction::ClosePane { pane_id, confirmed } => {
            pane::close_pane(state, id, pane_id, confirmed)?
        }
        GridAction::CloseTab { tab_id, confirmed } => tab::close_tab(state, id, tab_id, confirmed)?,
        GridAction::ResizePane {
            tab_id,
            pane_id,
            other_pane_id,
            dir,
            position,
        } => pane::resize_pane(state, id, tab_id, pane_id, other_pane_id, dir, position)?,
        GridAction::SwapPanes {
            pane_id,
            other_pane_id,
        } => pane::swap_panes(state, id, pane_id, other_pane_id)?,
        GridAction::InvokeControl { input_seq, .. } => {
            control::invoke(shared, state, id, limits, configured, input_seq)?
        }
    })
}

/// Resolve only the configured command named by an InvokeControl request, after the
/// epoch, revision, confirmation and target checks.
fn configured_control(
    state: &State,
    client: &Subscription,
    id: u64,
    message: &GridClientMessage,
) -> Result<Option<(usize, Cmd)>, GridError> {
    Ok(
        if let GridClientMessage::Action {
            daemon_epoch,
            action:
                GridAction::InvokeControl {
                    revision,
                    id: control_id,
                    pane_id,
                    confirmed,
                    ..
                },
            ..
        } = message
        {
            if daemon_epoch != state.events.epoch() {
                return Err(GridError::WrongEpoch);
            }
            if control_id.len() > METADATA_BYTES {
                return Err(GridError::LimitExceeded);
            }
            let (model, mut commands) = controls(state)?;
            let control = model.control(control_id).ok_or(GridError::InvalidRequest)?;
            if model.revision != *revision
                || control.action != GridControlAction::Core
                || (control.confirmation && !confirmed)
            {
                return Err(GridError::InvalidRequest);
            }
            let pane = usize::try_from(*pane_id).map_err(|_| GridError::StaleTarget)?;
            let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
            if state.sessions[si].id != client.workspace || state.active_pane(si) != pane {
                return Err(GridError::StaleTarget);
            }
            let version = client
                .acknowledged
                .get(&pane)
                .ok_or(GridError::StaleTarget)?;
            validate_target(
                state,
                id,
                &GridTarget {
                    daemon_epoch: daemon_epoch.clone(),
                    pane_id: *pane_id,
                    grid_epoch: version.grid,
                },
            )?;
            Some((
                pane,
                commands
                    .remove(control_id)
                    .ok_or(GridError::InvalidRequest)?,
            ))
        } else {
            None
        },
    )
}
