//! Close commands for InvokeControl: kill the pane, or the whole tab.
use super::Origin;
use crate::commands::Cmd;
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
        Cmd::KillPane => {
            if !state.kill_pane(pane) {
                return Err(GridError::StaleTarget);
            }
        }
        Cmd::KillWindow { target } => {
            // `,&` is always confirmed (see control_action). Only the
            // target pane's own tab is reachable: an explicit
            // `-t SESSION:IDX` in a configured binding is not a
            // stable-ID request, so it is refused instead of resolved
            // by name.
            if target.is_some() {
                return Err(GridError::InvalidRequest);
            }
            let workspace = state.desktop.clients[&id].workspace;
            // A pane that already exited is not a reason to stop half
            // way: remove every leaf of the tab. A live pane is closed; an
            // orphan leaf (its pane is already gone from `panes`) is only
            // unlinked, since there is no process to kill. Both count as
            // removed, so the tab always leaves the layout completely.
            // The invoking pane is live (validate_target), so `killed` is
            // never 0 here; the StaleTarget guard stays as a backstop.
            let mut killed = 0usize;
            for victim in state.sessions[si].windows[wi].panes() {
                if state.kill_pane(victim) || state.remove_orphan_leaf(victim) {
                    killed += 1;
                }
            }
            if killed == 0 {
                return Err(GridError::StaleTarget);
            }
            // The tab is gone. Re-anchor on the same workspace, or move
            // this viewer to the most recently used one when the
            // workspace closed with its last tab.
            match state
                .sessions
                .iter()
                .position(|session| session.id == workspace)
            {
                Some(remaining) => selected = state.active_pane(remaining),
                None => {
                    let next = state
                        .sessions
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, session)| (session.last_used, session.id))
                        .map(|(index, _)| index);
                    match next {
                        Some(index) => {
                            let workspace = state.sessions[index].id;
                            selected = state.active_pane(index);
                            state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
                        }
                        // Nothing is left to show; the reply carries no
                        // pane and the next capture resyncs the viewer.
                        None => return Ok(None),
                    }
                }
            }
        }
        _ => return Err(GridError::InvalidRequest),
    }
    Ok(Some(selected))
}
