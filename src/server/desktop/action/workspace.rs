//! Workspace actions: the viewer's workspace selection and rename.
use crate::server::desktop::*;

/// Point this native viewer at `workspace` with the `select_workspace` message policy:
/// shared-view re-pointing, `last_used`, the viewer's own workspace and the native
/// invalidation. `switch-client` deliberately does not use it (invoking viewer only).
pub(super) fn select_workspace(
    state: &mut State,
    id: u64,
    workspace: usize,
) -> Result<usize, GridError> {
    let si = state
        .sessions
        .iter()
        .position(|session| session.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    let previous = state
        .target_session(None)
        .ok()
        .map(|si| state.sessions[si].id);
    let previous_name = previous.and_then(|previous| {
        state
            .sessions
            .iter()
            .find(|session| session.id == previous)
            .map(|session| session.name.clone())
    });
    let selected_name = state.sessions[si].name.clone();
    // Match workspace focus policy without switch_session's implicit resize.
    for client in state.clients.values_mut() {
        if Some(client.session.as_str()) == previous_name.as_deref() {
            client.session = selected_name.clone();
            client.frame.invalidate();
        }
    }
    state.sessions[si].last_used = Instant::now();
    state
        .desktop
        .clients
        .get_mut(&id)
        .ok_or(GridError::StaleTarget)?
        .workspace = workspace;
    if let Some(previous) = previous {
        state.desktop.shared_workspace_changed(previous, workspace);
    }
    Ok(si)
}

pub(super) fn select(
    state: &mut State,
    id: u64,
    daemon_epoch: String,
    workspace_id: u64,
) -> Result<(), GridError> {
    if daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    if state.desktop.clients[&id].composition.is_some() {
        return Err(GridError::StaleTarget);
    }
    let workspace = usize::try_from(workspace_id).map_err(|_| GridError::StaleTarget)?;
    select_workspace(state, id, workspace)?;
    Ok(())
}

pub(super) fn rename(
    state: &mut State,
    id: u64,
    workspace_id: u64,
    name: String,
) -> Result<Option<u64>, GridError> {
    grid::validate_display_name(&name)?;
    if crate::workspace::reserved_name(&name, 'w') {
        return Err(GridError::InvalidRequest);
    }
    let workspace = usize::try_from(workspace_id).map_err(|_| GridError::StaleTarget)?;
    let si = state
        .sessions
        .iter()
        .position(|session| session.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    if workspace != state.desktop.clients[&id].workspace {
        return Err(GridError::StaleTarget);
    }
    if state
        .sessions
        .iter()
        .enumerate()
        .any(|(index, session)| index != si && session.name == name)
    {
        return Err(GridError::InvalidRequest);
    }
    let old = std::mem::replace(&mut state.sessions[si].name, name.clone());
    // Every attached client re-points by name, exactly as the API does.
    for client in state.clients.values_mut().filter(|c| c.session == old) {
        client.session = name.clone();
        client.frame.invalidate();
    }
    let active = state.active_pane(si);
    state.events.record(
        "workspace.renamed",
        None,
        serde_json::json!({
            "workspace_id": crate::workspace::workspace_id_str(workspace),
            "name": name,
        }),
    );
    state.relayout_pane(active);
    let target_pane = Some(active as u64);
    Ok(target_pane)
}
