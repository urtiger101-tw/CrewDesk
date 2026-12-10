//! Pane actions: create, layout, auto-focus, close, swap and resize.
use crate::server::autofocus;
use crate::server::desktop::target::retarget_after_close;
use crate::server::desktop::*;

pub(super) fn new_pane(
    shared: &Shared,
    state: &mut State,
    id: u64,
    limits: &GridLimits,
    pane_id: u64,
    profile: Option<String>,
    account: Option<String>,
) -> Result<Option<u64>, GridError> {
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    if !state.panes.contains_key(&pane)
        || state.sessions[si].id != state.desktop.clients[&id].workspace
    {
        return Err(GridError::StaleTarget);
    }
    if state.sessions[si].windows[wi].panes().len() >= usize::from(limits.max_panes) {
        return Err(GridError::LimitExceeded);
    }
    let resolved = profile
        .as_deref()
        .map(|name| crate::profile::resolve(state, name, Default::default(), None, None))
        .transpose()
        .map_err(|_| GridError::InvalidRequest)?;
    if let Some(name) = account.as_deref() {
        crate::account::require(name).map_err(|_| GridError::InvalidRequest)?;
    }
    let command = resolved.as_ref().map(|p| p.command.clone());
    let shell = crate::workspace::startup_shell(state, command.as_deref())
        .map_err(|_| GridError::SpawnFailed)?;
    let native_startup = shell.is_some();
    let created = state
        .split_pane(
            shared,
            pane,
            crate::layout::Dir::H,
            crate::server::SplitOptions {
                focus: true,
                cwd: resolved.as_ref().and_then(|p| p.cwd.clone()),
                profile,
                profile_env: resolved.map(|p| p.env),
                account,
                shell,
                ..Default::default()
            },
        )
        .map_err(|_| GridError::SpawnFailed)?;
    let target_pane = Some(created as u64);
    crate::server::State::submit_startup(
        shared,
        created,
        command,
        native_startup,
        crate::server::StartupSource::Human,
    );
    Ok(target_pane)
}

pub(super) fn layout(
    state: &mut State,
    id: u64,
    pane_id: u64,
    name: String,
) -> Result<Option<u64>, GridError> {
    if name.len() > 32 {
        return Err(GridError::InvalidRequest);
    }
    let preset: crate::layout::Preset = name.parse().map_err(|_| GridError::InvalidRequest)?;
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    if !state.panes.contains_key(&pane)
        || state.sessions[si].id != state.desktop.clients[&id].workspace
    {
        return Err(GridError::StaleTarget);
    }
    state.select_layout(si, wi, preset);
    let target_pane = Some(pane as u64);
    Ok(target_pane)
}

pub(super) fn set_auto_focus(
    state: &mut State,
    id: u64,
    pane_id: u64,
    enabled: bool,
) -> Result<Option<u64>, GridError> {
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    if state.sessions[si].id != state.desktop.clients[&id].workspace {
        return Err(GridError::StaleTarget);
    }
    state
        .panes
        .get_mut(&pane)
        .ok_or(GridError::StaleTarget)?
        .auto_focus_disabled = !enabled;
    if enabled && state.cfg.auto_focus == autofocus::Mode::Off {
        // An explicit GUI enable includes attention that arrived while disabled.
        // Re-observe on the next tick so the normal typing/IME/history guards apply.
        state.autofocus = autofocus::Tracker::default();
    }
    state.cfg.auto_focus = if enabled {
        autofocus::Mode::On
    } else {
        autofocus::Mode::Off
    };
    let target_pane = Some(pane as u64);
    Ok(target_pane)
}

pub(super) fn close_pane(
    state: &mut State,
    id: u64,
    pane_id: u64,
    confirmed: bool,
) -> Result<Option<u64>, GridError> {
    // Same policy as the configured kill-pane binding: always confirmed.
    if !confirmed {
        return Err(GridError::InvalidRequest);
    }
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    let workspace = state.desktop.clients[&id].workspace;
    // A live pane is killed; an orphan leaf (its process already gone) is unlinked,
    // like kill-window does, so the GUI can always clear it.
    if state.sessions[si].id != workspace
        || !(state.kill_pane(pane) || state.remove_orphan_leaf(pane))
    {
        return Err(GridError::StaleTarget);
    }
    let target_pane = retarget_after_close(state, id, workspace);
    Ok(target_pane)
}

pub(super) fn swap_panes(
    state: &mut State,
    id: u64,
    pane_id: u64,
    other_pane_id: u64,
) -> Result<Option<u64>, GridError> {
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let other = usize::try_from(other_pane_id).map_err(|_| GridError::StaleTarget)?;
    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    if state.sessions[si].id != state.desktop.clients[&id].workspace
        || !state.panes.contains_key(&pane)
        || !state.panes.contains_key(&other)
        || state.locate(other) != Some((si, wi))
    {
        return Err(GridError::StaleTarget);
    }
    state
        .swap_panes(pane, other)
        .map_err(|_| GridError::InvalidRequest)?;
    let target_pane = Some(pane as u64);
    Ok(target_pane)
}

pub(super) fn resize_pane(
    state: &mut State,
    id: u64,
    tab_id: u64,
    pane_id: u64,
    other_pane_id: u64,
    dir: crate::layout::Dir,
    position: Option<f32>,
) -> Result<Option<u64>, GridError> {
    resize_panes(state, id, tab_id, pane_id, other_pane_id, dir, position)?;
    Ok(Some(pane_id))
}

/// Resize only the requesting viewer's current tab, never a background or foreign
/// layout. No focus mutation: resizing a divider must not steal terminal focus.
fn resize_panes(
    state: &mut State,
    client_id: u64,
    tab_id: u64,
    pane_id: u64,
    other_pane_id: u64,
    dir: crate::layout::Dir,
    position: Option<f32>,
) -> Result<(), GridError> {
    if position.is_some_and(|p| !p.is_finite()) {
        return Err(GridError::InvalidRequest);
    }
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let other = usize::try_from(other_pane_id).map_err(|_| GridError::StaleTarget)?;
    let workspace = state
        .desktop
        .clients
        .get(&client_id)
        .ok_or(GridError::StaleTarget)?
        .workspace;
    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    let session = &state.sessions[si];
    let window = &session.windows[wi];
    if session.id != workspace
        || session.active != wi
        || window.id as u64 != tab_id
        || state.locate(other) != Some((si, wi))
        || !state.panes.contains_key(&pane)
        || !state.panes.contains_key(&other)
    {
        return Err(GridError::StaleTarget);
    }
    if window.zoomed {
        return Err(GridError::InvalidRequest);
    }
    let area = state.desktop.native_viewport(workspace).map_or_else(
        || state.pane_area(session),
        |v| crate::layout::Rect {
            x: 0,
            y: 0,
            w: v.cols,
            h: v.rows,
        },
    );
    let (origin, extent) = if dir == crate::layout::Dir::H {
        (area.x, area.w)
    } else {
        (area.y, area.h)
    };
    if position.is_some_and(|p| p < f32::from(origin) || p > f32::from(origin) + f32::from(extent))
    {
        return Err(GridError::InvalidRequest);
    }
    let window = &mut state.sessions[si].windows[wi];
    if !window.layout.set_boundary(pane, other, dir, position, area) {
        return Err(GridError::InvalidRequest);
    }
    window.layout_preset = None;
    // The established path resizes only changed PTYs and marks state dirty for
    // frame publication and the existing snapshot/autosave persistence path.
    state.relayout(si);
    Ok(())
}
