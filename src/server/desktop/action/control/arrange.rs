//! Arrangement commands for InvokeControl: layouts, auto-focus, pane resize and swap, window order.
use super::Origin;
use crate::commands::Cmd;
use crate::layout::{Dir, Move};
use crate::server::desktop::*;

pub(super) fn run(
    state: &mut State,
    origin: Origin,
    command: Cmd,
) -> Result<Option<usize>, GridError> {
    let Origin { pane, si, wi } = origin;
    match command {
        Cmd::SelectLayout(_) | Cmd::NextLayout => {
            let preset = match command {
                Cmd::SelectLayout(preset) => preset,
                _ => state.sessions[si].windows[wi]
                    .layout_preset
                    .map(crate::layout::Preset::next)
                    .unwrap_or(crate::layout::Preset::EvenHorizontal),
            };
            state.select_layout(si, wi, preset);
        }
        Cmd::ToggleAutoFocus => {
            state
                .exec_global(Cmd::ToggleAutoFocus)
                .map_err(|_| GridError::InvalidRequest)?;
        }
        Cmd::ResizePane(direction, cells) => {
            let area = state.pane_area(&state.sessions[si]);
            let (axis, sign, total) = match direction {
                Move::Left => (Dir::H, -1.0, area.w),
                Move::Right => (Dir::H, 1.0, area.w),
                Move::Up => (Dir::V, -1.0, area.h),
                Move::Down => (Dir::V, 1.0, area.h),
            };
            state.sessions[si].windows[wi].layout.resize(
                pane,
                axis,
                sign * cells as f32 / total.max(1) as f32,
            );
            state.relayout(si);
        }
        Cmd::SwapPane {
            source,
            target,
            backward,
        } => {
            let source = source.unwrap_or(pane);
            let (source_si, source_wi) = state.locate(source).ok_or(GridError::StaleTarget)?;
            if (source_si, source_wi) != (si, wi) {
                return Err(GridError::StaleTarget);
            }
            let panes = state.sessions[si].windows[wi].panes();
            let index = panes
                .iter()
                .position(|candidate| *candidate == source)
                .ok_or(GridError::StaleTarget)?;
            let target = target.unwrap_or(
                panes[(index + if backward { panes.len() - 1 } else { 1 }) % panes.len()],
            );
            state
                .swap_panes(source, target)
                .map_err(|_| GridError::InvalidRequest)?;
        }
        Cmd::MoveWindow { backward } => {
            let count = state.sessions[si].windows.len();
            let slot = if backward {
                wi.saturating_sub(1)
            } else {
                (wi + 2).min(count)
            };
            crate::workspace::order::tab(state, si, wi, slot)
                .map_err(|_| GridError::InvalidRequest)?;
        }
        _ => return Err(GridError::InvalidRequest),
    }
    Ok(Some(pane))
}
