//! InvokeControl: run one configured command against the invoking viewer's pane.
use crate::commands::Cmd;
use crate::server::desktop::*;

mod arrange;
mod create;
mod focus;
mod kill;

/// The invoking pane and its tab position, resolved once before a command runs.
#[derive(Clone, Copy)]
struct Origin {
    pane: usize,
    si: usize,
    wi: usize,
}

pub(super) fn invoke(
    shared: &Shared,
    state: &mut State,
    id: u64,
    limits: &GridLimits,
    configured: Option<(usize, Cmd)>,
    input_seq: u64,
) -> Result<Option<u64>, GridError> {
    let (pane, command) = configured.ok_or(GridError::InvalidRequest)?;
    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    state
        .desktop
        .clients
        .get_mut(&id)
        .unwrap()
        .input
        .accept(input_seq)?;
    let Some(selected) = run(shared, state, id, limits, Origin { pane, si, wi }, command)? else {
        return Ok(None);
    };
    // Focus memory moves only when the command actually changed the target pane.
    if selected != pane {
        state.desktop.clients.get_mut(&id).unwrap().focus.prior = Some(pane);
    }
    Ok(Some(selected as u64))
}

/// Route by command family. `None` means the command left no pane to select.
fn run(
    shared: &Shared,
    state: &mut State,
    id: u64,
    limits: &GridLimits,
    origin: Origin,
    command: Cmd,
) -> Result<Option<usize>, GridError> {
    match command {
        Cmd::SplitWindow { .. } | Cmd::NewWindow { .. } => {
            create::run(shared, state, limits, origin, command)
        }
        Cmd::Zoom
        | Cmd::NextPane
        | Cmd::LastPane
        | Cmd::SelectPane(_)
        | Cmd::NextWindow
        | Cmd::PrevWindow
        | Cmd::SelectWindow(_)
        | Cmd::NextAttention { .. }
        | Cmd::SwitchClient { .. } => focus::run(state, id, origin, command),
        Cmd::SelectLayout(_)
        | Cmd::NextLayout
        | Cmd::ToggleAutoFocus
        | Cmd::ResizePane(..)
        | Cmd::SwapPane { .. }
        | Cmd::MoveWindow { .. } => arrange::run(state, origin, command),
        Cmd::KillPane | Cmd::KillWindow { .. } => kill::run(state, id, origin, command),
        Cmd::SourceFile(path) => source_file(state, origin.si, path),
        _ => Err(GridError::InvalidRequest),
    }
}

fn source_file(
    state: &mut State,
    si: usize,
    path: Option<String>,
) -> Result<Option<usize>, GridError> {
    // The private daemon config, or one explicitly named file; a
    // configured binding is server-owned, and an explicit path
    // is validated against the protected original-Crew roots
    // inside `reload_config`.
    if state.reload_config(path.as_deref()).is_err() {
        // A failing config `commands` list can leave the new
        // bindings applied before the error: republish so native
        // viewers never keep stale controls or prefix.
        state.mark_dirty();
        state.desktop.invalidate();
        return Err(GridError::InvalidRequest);
    }
    // Bindings, prefix and labels may all have changed: the frame
    // and the Controls model are republished below.
    Ok(Some(state.active_pane(si)))
}
