//! Focus commands for InvokeControl: zoom, pane and window moves, attention and client switch.
use super::Origin;
use crate::commands::Cmd;
use crate::server::desktop::controls::next_attention_target;
use crate::server::desktop::*;

pub(super) fn run(
    state: &mut State,
    id: u64,
    origin: Origin,
    command: Cmd,
) -> Result<Option<usize>, GridError> {
    let Origin { pane, si, wi } = origin;
    let mut selected = pane;
    match command {
        Cmd::Zoom => {
            let window = &mut state.sessions[si].windows[wi];
            window.zoomed = !window.zoomed && window.panes().len() > 1;
            state.relayout(si);
        }
        Cmd::NextPane => {
            let window = &mut state.sessions[si].windows[wi];
            let panes = window.panes();
            let index = panes
                .iter()
                .position(|candidate| *candidate == pane)
                .ok_or(GridError::StaleTarget)?;
            selected = panes[(index + 1) % panes.len()];
            // Existing next-pane keeps canonical zoom active on the next pane.
            window.active = selected;
            if window.zoomed {
                state.relayout(si);
            }
        }
        Cmd::LastPane => {
            selected = state.desktop.clients[&id]
                .focus
                .prior
                .ok_or(GridError::StaleTarget)?;
            let (target_si, target_wi) = state.locate(selected).ok_or(GridError::StaleTarget)?;
            let workspace = state.sessions[target_si].id;
            state.sessions[target_si].windows[target_wi].zoomed = false;
            if !state.focus_pane(selected) {
                return Err(GridError::StaleTarget);
            }
            state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
        }
        Cmd::SelectPane(direction) => {
            let session = &state.sessions[si];
            let window = &session.windows[wi];
            let rects = state.visible_rects(session, window);
            if let Some(next) = crate::layout::neighbor(&rects, pane, direction) {
                selected = next;
                state.sessions[si].windows[wi].active = next;
                state.sessions[si].windows[wi].zoomed = false;
                state.relayout(si);
            }
        }
        Cmd::NextWindow | Cmd::PrevWindow | Cmd::SelectWindow(_) => {
            let session = &mut state.sessions[si];
            let count = session.windows.len();
            session.active = match command {
                Cmd::NextWindow => (session.active + 1) % count,
                Cmd::PrevWindow => (session.active + count - 1) % count,
                Cmd::SelectWindow(index) if index < count => index,
                _ => return Err(GridError::StaleTarget),
            };
            selected = session.windows[session.active].active;
            state.relayout(si);
        }
        Cmd::NextAttention { backward } => {
            // With nothing else waiting, the invoking pane stays selected and
            // focus, zoom and layout are untouched, as the TUI's
            // `next-attention` leaves focus alone. A stale origin never gets
            // here: the control gate has already located it, so an error
            // below means a real failure.
            if let Some(next) = next_attention_target(pane, backward, state) {
                selected = next;
                let (target_si, target_wi) =
                    state.locate(selected).ok_or(GridError::StaleTarget)?;
                let target_workspace = state.sessions[target_si].id;
                let target = &state.sessions[target_si];
                let changes = target.active != target_wi
                    || target.windows[target_wi].active != selected
                    || target.windows[target_wi].zoomed;
                // Same sharing rules as `autofocus_jump`: this viewer
                // always resets its prior pane and pending edge; other
                // native viewers follow only a shared view change.
                let affected: Vec<_> = state
                    .desktop
                    .autofocus_viewers(&state.sessions)
                    .into_iter()
                    .filter(|viewer| {
                        viewer.id == native_viewer_id(id)
                            || (changes && viewer.session == target_workspace)
                    })
                    .collect();
                state
                    .desktop
                    .note_shared_jump(&affected, selected, false, Instant::now());
                state.sessions[target_si].windows[target_wi].zoomed = false;
                if !state.focus_pane(selected) {
                    return Err(GridError::StaleTarget);
                }
                state.desktop.clients.get_mut(&id).unwrap().workspace = target_workspace;
            }
        }
        Cmd::SwitchClient { next } => {
            // Maps onto the client's own workspace selection: only the
            // invoking viewer moves.
            let current_workspace = state.desktop.clients[&id].workspace;
            if let Some(current) = state
                .sessions
                .iter()
                .position(|session| session.id == current_workspace)
            {
                let count = state.sessions.len();
                if count > 1 {
                    let index = if next {
                        (current + 1) % count
                    } else {
                        (current + count - 1) % count
                    };
                    // Only this viewer's own workspace changes: unlike the
                    // `select_workspace` message it neither repoints shared
                    // TUI/native views nor touches the MRU order.
                    state.desktop.clients.get_mut(&id).unwrap().workspace =
                        state.sessions[index].id;
                    selected = state.active_pane(index);
                }
            }
        }
        _ => return Err(GridError::InvalidRequest),
    }
    Ok(Some(selected))
}
