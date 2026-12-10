//! Tab actions: create, rename and close.
use crate::server::desktop::target::retarget_after_close;
use crate::server::desktop::*;

pub(super) fn new_tab(
    shared: &Shared,
    state: &mut State,
    id: u64,
    workspace_id: u64,
    profile: Option<String>,
    account: Option<String>,
) -> Result<Option<u64>, GridError> {
    let workspace = usize::try_from(workspace_id).map_err(|_| GridError::StaleTarget)?;
    let si = state
        .sessions
        .iter()
        .position(|s| s.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    if workspace != state.desktop.clients[&id].workspace {
        return Err(GridError::StaleTarget);
    }
    if state
        .sessions
        .iter()
        .map(|s| s.windows.len())
        .sum::<usize>()
        >= METADATA_ITEMS
    {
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
    let cwd = resolved.as_ref().and_then(|p| p.cwd.clone());
    state
        .new_tab(
            shared,
            si,
            None,
            cwd,
            crate::server::Launch {
                profile,
                profile_env: resolved.map(|p| p.env),
                account,
                shell,
                ..Default::default()
            },
            true,
        )
        .map_err(|_| GridError::SpawnFailed)?;
    let target_pane = Some(state.active_pane(si) as u64);
    crate::server::State::submit_startup(
        shared,
        state.active_pane(si),
        command,
        native_startup,
        crate::server::StartupSource::Human,
    );
    Ok(target_pane)
}

pub(super) fn rename_tab(
    state: &mut State,
    id: u64,
    tab_id: u64,
    name: String,
) -> Result<Option<u64>, GridError> {
    grid::validate_display_name(&name)?;
    if crate::workspace::reserved_name(&name, 't') {
        return Err(GridError::InvalidRequest);
    }
    let tab = usize::try_from(tab_id).map_err(|_| GridError::StaleTarget)?;
    let workspace = state.desktop.clients[&id].workspace;
    let si = state
        .sessions
        .iter()
        .position(|session| session.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    let wi = state.sessions[si]
        .windows
        .iter()
        .position(|window| window.id == tab)
        .ok_or(GridError::StaleTarget)?;
    // Same fields and event as the JSON `tab rename` API so names,
    // auto-naming flags, persistence and event consumers agree.
    if state.sessions[si]
        .windows
        .iter()
        .enumerate()
        .any(|(index, window)| index != wi && window.name == name)
    {
        return Err(GridError::InvalidRequest);
    }
    let window = &mut state.sessions[si].windows[wi];
    window.name = name.clone();
    window.manual_name = true;
    let active = window.active;
    state.events.record(
        "tab.renamed",
        None,
        serde_json::json!({
            "tab_id": crate::workspace::tab_id_str(tab),
            "name": name,
        }),
    );
    // A tab name feeds the pane title in the layout, so republish the
    // frame metadata (and the controls fingerprint) like any rename.
    state.relayout_pane(active);
    let target_pane = Some(active as u64);
    Ok(target_pane)
}

pub(super) fn close_tab(
    state: &mut State,
    id: u64,
    tab_id: u64,
    confirmed: bool,
) -> Result<Option<u64>, GridError> {
    // Same policy as ClosePane: closing kills the tab's processes, so always confirmed.
    if !confirmed {
        return Err(GridError::InvalidRequest);
    }
    let tab = usize::try_from(tab_id).map_err(|_| GridError::StaleTarget)?;
    let workspace = state.desktop.clients[&id].workspace;
    let si = state
        .sessions
        .iter()
        .position(|s| s.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    let wi = state.sessions[si]
        .windows
        .iter()
        .position(|w| w.id == tab)
        .ok_or(GridError::StaleTarget)?;
    // Same teardown as the CLI `tab close`: kill every pane of the tab. An orphan
    // leaf (its process already gone) is unlinked, so the GUI can always clear it.
    // The tab disappears when its last leaf exits.
    for pane in state.sessions[si].windows[wi].panes() {
        if !(state.kill_pane(pane) || state.remove_orphan_leaf(pane)) {
            return Err(GridError::StaleTarget);
        }
    }
    let target_pane = retarget_after_close(state, id, workspace);
    Ok(target_pane)
}
