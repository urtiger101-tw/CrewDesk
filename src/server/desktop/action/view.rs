//! Viewer actions: focus, composition, viewport, scroll, copy buffer and quit.
use crate::server::desktop::target::{validate_input_target, validate_target};
use crate::server::desktop::*;

pub(super) fn composition(
    state: &mut State,
    id: u64,
    target: GridTarget,
    active: bool,
) -> Result<Option<u64>, GridError> {
    let pane = validate_input_target(state, id, &target)?;
    let target_pane = Some(pane as u64);
    let client = state.desktop.clients.get_mut(&id).unwrap();
    client.composition = active.then_some(target);
    client.focus.last_input = Some(Instant::now());
    Ok(target_pane)
}

pub(super) fn select_pane(
    state: &mut State,
    id: u64,
    target: GridTarget,
) -> Result<Option<u64>, GridError> {
    let pane = validate_target(state, id, &target)?;
    let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    let workspace = state.sessions[si].id;
    state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
    if !state.focus_pane(pane) {
        return Err(GridError::StaleTarget);
    }
    let target_pane = Some(pane as u64);
    Ok(target_pane)
}

pub(super) fn select_tab(
    state: &mut State,
    id: u64,
    daemon_epoch: String,
    tab_id: u64,
) -> Result<Option<u64>, GridError> {
    if daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    if state.desktop.clients[&id].composition.is_some() {
        return Err(GridError::StaleTarget);
    }
    let tab = usize::try_from(tab_id).map_err(|_| GridError::StaleTarget)?;
    let (workspace, pane) = state
        .sessions
        .iter()
        .find_map(|s| {
            s.windows
                .iter()
                .find(|w| w.id == tab)
                .map(|w| (s.id, w.active))
        })
        .ok_or(GridError::StaleTarget)?;
    if !state.panes.contains_key(&pane) {
        return Err(GridError::StaleTarget);
    }
    state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
    if !state.focus_pane(pane) {
        return Err(GridError::StaleTarget);
    }
    let target_pane = Some(pane as u64);
    Ok(target_pane)
}

pub(super) fn resize_viewport(
    state: &mut State,
    id: u64,
    limits: &GridLimits,
    daemon_epoch: String,
    viewport: Viewport,
    foreground: bool,
) -> Result<(), GridError> {
    if daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    if viewport.cols == 0
        || viewport.rows == 0
        || viewport.cols > limits.max_cols
        || viewport.rows > limits.max_rows
    {
        return Err(GridError::InvalidGeometry);
    }
    if foreground {
        let workspace = state.desktop.clients[&id].workspace;
        state.desktop_resize(workspace, viewport)?;
    }
    state.desktop.clients.get_mut(&id).unwrap().viewport = viewport;
    Ok(())
}

pub(super) fn set_scroll(
    state: &mut State,
    id: u64,
    target: GridTarget,
    offset_from_live_rows: u32,
) -> Result<Option<u64>, GridError> {
    let pane = validate_target(state, id, &target)?;
    if state.panes[&pane].parser.screen().alternate_screen() && offset_from_live_rows != 0 {
        return Err(GridError::InvalidRequest);
    }
    // Anchor the offset at the history it was chosen against; capture keeps it on that
    // content as output adds rows (see `ScrollPin`).
    let rows = state.panes[&pane]
        .parser
        .screen()
        .retained_scrollback_rows();
    let grid = state
        .desktop
        .panes
        .get(&pane)
        .map_or(0, |version| version.grid);
    state
        .desktop
        .clients
        .get_mut(&id)
        .unwrap()
        .scroll
        .insert(pane, ScrollPin::new(offset_from_live_rows, rows, grid));
    let target_pane = Some(pane as u64);
    Ok(target_pane)
}

pub(super) fn set_copy_buffer(
    state: &mut State,
    limits: &GridLimits,
    text: String,
) -> Result<(), GridError> {
    if text.len() > limits.max_text_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    state.buffer = Some(text);
    Ok(())
}

pub(super) fn quit_all(
    state: &State,
    expected_epoch: String,
    explicit_confirmation: bool,
) -> Result<(), GridError> {
    if expected_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    if !explicit_confirmation {
        return Err(GridError::InvalidRequest);
    }
    // The worker sends this accepted receipt outside State, then invokes
    // the private daemon's existing kill_session/persist-clear path.
    Ok(())
}
