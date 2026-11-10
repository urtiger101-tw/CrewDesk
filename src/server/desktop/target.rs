//! Target checks and retargeting shared by the request handlers.
use crate::server::desktop::*;

pub(super) fn validate_target(
    state: &State,
    client: u64,
    target: &GridTarget,
) -> Result<usize, GridError> {
    if target.daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    let pane = usize::try_from(target.pane_id).map_err(|_| GridError::StaleTarget)?;
    if !state.panes.contains_key(&pane) || state.locate(pane).is_none() {
        return Err(GridError::StaleTarget);
    }
    let subscription = state
        .desktop
        .clients
        .get(&client)
        .ok_or(GridError::StaleTarget)?;
    let current = state
        .desktop
        .panes
        .get(&pane)
        .ok_or(GridError::StaleTarget)?;
    if current.grid != target.grid_epoch
        || subscription
            .acknowledged
            .get(&pane)
            .is_none_or(|v| v.grid != target.grid_epoch)
    {
        return Err(GridError::StaleTarget);
    }
    if subscription
        .composition
        .as_ref()
        .is_some_and(|pinned| pinned != target)
    {
        return Err(GridError::StaleTarget);
    }
    Ok(pane)
}

/// Validate a pane-addressed text/key/paste/composition target. Unlike coordinate-based
/// `Pointer` or `HistoryPage` requests, character input remains valid for an existing
/// acknowledged pane even when `grid_epoch` advanced (e.g. during a viewport resize or
/// alternate-screen toggle) before the client has acknowledged the next snapshot.
pub(super) fn validate_input_target(
    state: &State,
    client: u64,
    target: &GridTarget,
) -> Result<usize, GridError> {
    if target.daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    let pane = usize::try_from(target.pane_id).map_err(|_| GridError::StaleTarget)?;
    if !state.panes.contains_key(&pane) || state.locate(pane).is_none() {
        return Err(GridError::StaleTarget);
    }
    let subscription = state
        .desktop
        .clients
        .get(&client)
        .ok_or(GridError::StaleTarget)?;
    let current = state
        .desktop
        .panes
        .get(&pane)
        .ok_or(GridError::StaleTarget)?;
    if target.grid_epoch == 0
        || target.grid_epoch > current.grid
        || subscription
            .acknowledged
            .get(&pane)
            .is_none_or(|v| v.grid == 0 || v.grid > current.grid)
    {
        return Err(GridError::StaleTarget);
    }
    if subscription.composition.as_ref().is_some_and(|pinned| {
        pinned.daemon_epoch != target.daemon_epoch || pinned.pane_id != target.pane_id
    }) {
        return Err(GridError::StaleTarget);
    }
    Ok(pane)
}

pub(super) fn request_id(message: &GridClientMessage) -> u64 {
    match message {
        GridClientMessage::Ack { request_id, .. }
        | GridClientMessage::Resync { request_id, .. }
        | GridClientMessage::TextCommit { request_id, .. }
        | GridClientMessage::Paste { request_id, .. }
        | GridClientMessage::Key { request_id, .. }
        | GridClientMessage::Pointer { request_id, .. }
        | GridClientMessage::Composition { request_id, .. }
        | GridClientMessage::SelectPane { request_id, .. }
        | GridClientMessage::SelectTab { request_id, .. }
        | GridClientMessage::SelectWorkspace { request_id, .. }
        | GridClientMessage::ResizeViewport { request_id, .. }
        | GridClientMessage::SetScroll { request_id, .. }
        | GridClientMessage::HistoryPage { request_id, .. }
        | GridClientMessage::Action { request_id, .. }
        | GridClientMessage::Resume { request_id, .. }
        | GridClientMessage::Detach { request_id, .. }
        | GridClientMessage::QuitAll { request_id, .. } => *request_id,
    }
}

pub(super) fn capability(message: &GridClientMessage) -> &'static str {
    match message {
        GridClientMessage::TextCommit { .. } => "text",
        GridClientMessage::Paste { .. } => "paste",
        GridClientMessage::Key { .. } => "key",
        GridClientMessage::Pointer { .. } => "pointer",
        GridClientMessage::Composition { .. } => "composition",
        GridClientMessage::SelectPane { .. }
        | GridClientMessage::SelectTab { .. }
        | GridClientMessage::SelectWorkspace { .. } => "focus",
        GridClientMessage::ResizeViewport { .. } => "resize",
        GridClientMessage::SetScroll { .. } => "scroll",
        GridClientMessage::HistoryPage { .. } => "history",
        GridClientMessage::Action { action, .. } => match action {
            GridAction::NewPane { .. } => "new_pane",
            GridAction::NewTab { .. } => "new_tab",
            GridAction::Layout { .. } => "layout",
            GridAction::SetAutoFocus { .. } => "autofocus",
            GridAction::InvokeControl { .. } | GridAction::SetCopyBuffer { .. } => "controls",
            GridAction::RenameTab { .. } | GridAction::RenameWorkspace { .. } => "rename",
            GridAction::ClosePane { .. } => "close_pane",
            GridAction::CloseTab { .. } => "close_tab",
            GridAction::SwapPanes { .. } => "move_pane",
            GridAction::ResizePane { .. } => "pane_resize",
        },
        GridClientMessage::Resume { .. } => "resume",
        GridClientMessage::QuitAll { .. } => "quit_all",
        _ => "full",
    }
}

/// After a pane closed, keep the viewer on its workspace, or move it to the most
/// recently used one when the workspace closed with its last pane. `None` means
/// nothing is left to show; the next capture resyncs the viewer.
pub(super) fn retarget_after_close(state: &mut State, id: u64, workspace: usize) -> Option<u64> {
    if let Some(remaining) = state.sessions.iter().position(|s| s.id == workspace) {
        return Some(state.active_pane(remaining) as u64);
    }
    let next = state
        .sessions
        .iter()
        .enumerate()
        .max_by_key(|(_, session)| (session.last_used, session.id))
        .map(|(index, _)| index)?;
    let workspace = state.sessions[next].id;
    state.desktop.clients.get_mut(&id)?.workspace = workspace;
    Some(state.active_pane(next) as u64)
}
