//! Capture: one consistent snapshot of the viewer's window, for a frame or a reply.
use crate::server::desktop::controls::{CachedControls, bounded_metadata, cached_controls};
use crate::server::desktop::export::export_pane;
use crate::server::desktop::*;

/// Screen content and mode changes advance the pane version; the offset is viewer-local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PaneView {
    pub(super) id: usize,
    pub(super) version: PaneVersion,
    scroll: u32,
}

pub(super) struct Capture {
    pub(super) grid: Option<(GridFrame, Vec<PaneView>)>,
    pub(super) controls: Option<Arc<CachedControls>>,
}

pub(super) fn capture(
    shared: &Shared,
    id: u64,
    acknowledged: Option<(&GridFrame, &[PaneView])>,
) -> Result<Capture, GridError> {
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    let controls = capture_controls(&mut state, id)?;
    let autofocus_enabled = state.cfg.auto_focus != autofocus::Mode::Off;
    let workspace = state
        .desktop
        .clients
        .get(&id)
        .ok_or(GridError::StaleTarget)?
        .workspace;
    let si = state
        .sessions
        .iter()
        .position(|s| s.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    let wi = state.sessions[si].active;
    let window = state.sessions[si]
        .windows
        .get(wi)
        .ok_or(GridError::StaleTarget)?;
    let visible: Vec<usize> = if window.zoomed {
        vec![window.active]
    } else {
        window.panes()
    };
    let limits = &state.desktop.clients[&id].limits;
    if visible.len() > usize::from(limits.max_panes)
        || state.sessions.len() > METADATA_ITEMS
        || state
            .sessions
            .iter()
            .map(|s| s.windows.len())
            .sum::<usize>()
            > METADATA_ITEMS
    {
        return Err(GridError::LimitExceeded);
    }
    let pane_metadata = pane_metadata(&state, &visible, &window.name, autofocus_enabled)?;
    let tab_states = tab_states(&state);
    let State {
        desktop,
        sessions,
        panes,
        events,
        ..
    } = &mut *state;
    let client = desktop.clients.get_mut(&id).ok_or(GridError::StaleTarget)?;
    let session = &sessions[si];
    let window = &session.windows[wi];
    // Preflight the exported DTO allocation BEFORE export. Export reads the live screen
    // through offset accessors, so retained history is never copied and does not count.
    let mut dto_bytes = 0usize;
    for pane in &visible {
        let source = panes.get(pane).ok_or(GridError::StaleTarget)?;
        let screen = source.parser.screen();
        let (rows, cols) = screen.size();
        if rows == 0 || cols == 0 || rows > client.limits.max_rows || cols > client.limits.max_cols
        {
            return Err(GridError::InvalidGeometry);
        }
        desktop
            .panes
            .entry(*pane)
            .or_insert_with(|| PaneVersion::new(screen.size(), screen.alternate_screen()));
        // Cell payload retained by this vt100 version is at most 22 UTF-8 bytes.
        dto_bytes = dto_bytes
            .checked_add(
                usize::from(rows) * usize::from(cols) * (std::mem::size_of::<GridCell>() + 22),
            )
            .and_then(|bytes| bytes.checked_add(usize::from(rows) * 64 + 4096))
            .ok_or(GridError::LimitExceeded)?;
    }
    if dto_bytes > client.limits.staging_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    if client.composition.as_ref().is_some_and(|target| {
        usize::try_from(target.pane_id).ok().is_none_or(|pane| {
            !panes.contains_key(&pane)
                || desktop.panes.get(&pane).is_none_or(|version| {
                    target.grid_epoch == 0 || target.grid_epoch > version.grid
                })
        })
    }) {
        client.composition = None;
    }
    let mut layouts = Vec::with_capacity(visible.len());
    let mut pane_views = Vec::with_capacity(visible.len());
    for pane in visible {
        let source = &panes[&pane];
        let rect = source.rect;
        let version = desktop.panes[&pane];
        layouts.push(PaneRect {
            pane_id: pane as u64,
            tab_id: window.id as u64,
            row: rect.y,
            col: rect.x,
            rows: version.size.0,
            cols: version.size.1,
        });
        let screen = source.parser.screen();
        let scroll = client.scroll.get_mut(&pane).map_or(0, |pin| {
            pin.follow(screen.retained_scrollback_rows(), version.grid)
        });
        pane_views.push(PaneView {
            id: pane,
            version,
            scroll,
        });
    }
    let mut frame = GridFrame {
        daemon_epoch: events.epoch().into(),
        view_revision: desktop.view_revision,
        viewport: Viewport {
            cols: session.cols,
            rows: session.rows,
        },
        workspaces: sessions
            .iter()
            .map(|s| WorkspaceMeta {
                workspace_id: s.id as u64,
                name: bounded_metadata(&s.name),
            })
            .collect(),
        tabs: sessions
            .iter()
            .flat_map(|s| {
                let tab_states = &tab_states;
                s.windows.iter().map(move |w| TabMeta {
                    tab_id: w.id as u64,
                    workspace_id: s.id as u64,
                    title: bounded_metadata(&w.name),
                    state: tab_states.get(&w.id).copied().flatten(),
                })
            })
            .collect(),
        active_workspace: Some(session.id as u64),
        active_tab: Some(window.id as u64),
        active_pane: Some(window.active as u64),
        focus: FocusState {
            autofocus: autofocus_enabled,
            composition_pane: client.composition.as_ref().map(|target| target.pane_id),
        },
        layouts,
        panes: Vec::new(),
        pane_metadata,
    };

    // Shared invalidations can be for an entirely different viewer. Recheck chrome and
    // viewer-local scroll first; an exact match needs no grid export or wire transaction.
    // A saturated revision can no longer prove that the screen stayed unchanged.
    if acknowledged.is_some_and(|(previous, views)| {
        views == pane_views
            && pane_views
                .iter()
                .all(|pane| pane.version.revision != u64::MAX)
            && same_view_metadata(previous, &frame)
    }) {
        return Ok(Capture {
            grid: None,
            controls,
        });
    }

    frame.panes = pane_views
        .iter()
        .map(|view| {
            export_pane(
                panes[&view.id].parser.screen(),
                view.id,
                view.version,
                view.scroll,
            )
        })
        .collect::<Result<_, _>>()?;
    Ok(Capture {
        grid: Some((frame, pane_views)),
        controls,
    })
}

/// Compare metadata and layout, ignoring the revision bumped by each shared invalidation.
pub(super) fn same_view_metadata(a: &GridFrame, b: &GridFrame) -> bool {
    // Keep this exhaustive so a new field cannot be silently skipped.
    let GridFrame {
        daemon_epoch,
        view_revision: _,
        viewport,
        workspaces,
        tabs,
        pane_metadata,
        active_workspace,
        active_tab,
        active_pane,
        focus,
        layouts,
        panes: _,
    } = a;
    *daemon_epoch == b.daemon_epoch
        && *viewport == b.viewport
        && *active_workspace == b.active_workspace
        && *active_tab == b.active_tab
        && *active_pane == b.active_pane
        && *focus == b.focus
        && *layouts == b.layouts
        && *workspaces == b.workspaces
        && *tabs == b.tabs
        && *pane_metadata == b.pane_metadata
}

/// Controls model for a client that asked for it; `None` otherwise.
fn capture_controls(state: &mut State, id: u64) -> Result<Option<Arc<CachedControls>>, GridError> {
    if state
        .desktop
        .clients
        .get(&id)
        .is_some_and(|client| client.capabilities.iter().any(|value| value == "controls"))
    {
        Ok(Some(cached_controls(state)?))
    } else {
        Ok(None)
    }
}

fn pane_metadata(
    state: &State,
    visible: &[usize],
    window_name: &str,
    autofocus_enabled: bool,
) -> Result<Vec<PaneMeta>, GridError> {
    let mut pane_metadata = Vec::with_capacity(visible.len());
    for &pane in visible {
        let source = state.panes.get(&pane).ok_or(GridError::StaleTarget)?;
        let explicit = source.agent.as_ref();
        let kind = explicit
            .map(|a| a.agent.as_str())
            .or_else(|| source.detected_agent.as_ref().map(|a| a.agent.as_str()));
        let presentation = state.metadata.presentation(
            crate::metadata::Key::Pane(pane),
            Instant::now(),
            kind,
            explicit.map(|a| a.source.as_str()),
        );
        // Use structured presentation/name/label fallbacks, excluding OSC hints,
        // screen contents, report messages and template-expanded tool metadata.
        let title = presentation
            .title
            .as_deref()
            .or(presentation.display_agent.as_deref())
            .or_else(|| explicit.and_then(|a| a.name.as_deref()))
            .or(kind)
            .or(source.label.as_deref())
            .unwrap_or(window_name);
        let agent = presentation
            .display_agent
            .as_deref()
            .or_else(|| explicit.and_then(|a| a.name.as_deref()))
            .or(kind)
            .map(bounded_metadata)
            .filter(|value| !value.is_empty());
        let semantic = crate::semantic::pane(source, &state.cfg);
        pane_metadata.push(PaneMeta {
            pane_id: pane as u64,
            title: bounded_metadata(title),
            agent,
            state: match semantic.status {
                crate::api::Status::Idle => PaneState::Idle,
                crate::api::Status::Working => PaneState::Working,
                crate::api::Status::Blocked => PaneState::Blocked,
                crate::api::Status::Done => PaneState::Done,
                crate::api::Status::Unknown => PaneState::Unknown,
            },
            autofocus: autofocus_enabled && !source.auto_focus_disabled,
        });
    }
    Ok(pane_metadata)
}

fn tab_states(state: &State) -> BTreeMap<usize, Option<PaneState>> {
    state
        .sessions
        .iter()
        .flat_map(|session| session.windows.iter())
        .map(|window| {
            let state = window
                .panes()
                .iter()
                .filter_map(|id| state.panes.get(id))
                .map(|pane| crate::semantic::pane(pane, &state.cfg).status)
                .filter_map(|status| match status {
                    crate::api::Status::Blocked => Some((3, PaneState::Blocked)),
                    crate::api::Status::Working => Some((2, PaneState::Working)),
                    crate::api::Status::Done => Some((1, PaneState::Done)),
                    crate::api::Status::Idle | crate::api::Status::Unknown => None,
                })
                .max_by_key(|(rank, _)| *rank)
                .map(|(_, state)| state);
            (window.id, state)
        })
        .collect()
}
