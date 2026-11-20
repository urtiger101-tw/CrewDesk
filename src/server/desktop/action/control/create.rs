//! Create commands for InvokeControl: split the window or open a new window.
use super::Origin;
use crate::commands::Cmd;
use crate::layout::Dir;
use crate::server::StartupSource;
use crate::server::desktop::*;

pub(super) fn run(
    shared: &Shared,
    state: &mut State,
    limits: &GridLimits,
    origin: Origin,
    command: Cmd,
) -> Result<Option<usize>, GridError> {
    let Origin { si, wi, .. } = origin;
    let selected = match command {
        Cmd::SplitWindow {
            horizontal,
            command,
        } => {
            if state.sessions[si].windows[wi].panes().len() >= usize::from(limits.max_panes) {
                return Err(GridError::LimitExceeded);
            }
            state
                .split(
                    shared,
                    si,
                    if horizontal { Dir::H } else { Dir::V },
                    command,
                    StartupSource::Human,
                )
                .map_err(|_| GridError::SpawnFailed)?
        }
        Cmd::NewWindow { name, command } => {
            if state
                .sessions
                .iter()
                .map(|s| s.windows.len())
                .sum::<usize>()
                >= METADATA_ITEMS
            {
                return Err(GridError::LimitExceeded);
            }
            state
                .new_window(shared, si, name, command, StartupSource::Human)
                .map_err(|_| GridError::SpawnFailed)?
        }
        _ => return Err(GridError::InvalidRequest),
    };
    Ok(Some(selected))
}
