//! History pages: an atomic, frame-bounded slice of one pane's scrollback.
use crate::server::desktop::export::screen_row;
use crate::server::desktop::target::validate_target;
use crate::server::desktop::*;
use std::sync::MutexGuard;

pub(super) struct HistoryQuery {
    pub(super) target: GridTarget,
    pub(super) history_epoch: u64,
    pub(super) offset_from_live_rows: u32,
    pub(super) count: u16,
}

pub(super) fn history_page(
    mut state: MutexGuard<'_, State>,
    id: u64,
    request: u64,
    limits: &GridLimits,
    query: HistoryQuery,
) -> Result<GridServerMessage, GridError> {
    let HistoryQuery {
        target,
        history_epoch,
        offset_from_live_rows,
        count,
    } = query;
    let pane = validate_target(&state, id, &target)?;
    let version = state.desktop.panes[&pane];
    if history_epoch != version.history {
        return Err(GridError::HistoryChanged);
    }
    if count == 0 || count > limits.max_history_rows {
        return Err(GridError::LimitExceeded);
    }
    state.desktop.clients.get_mut(&id).unwrap().focus.last_input = Some(Instant::now());
    // At most `max_history_rows` rows are read in place under the lock; the retained
    // history is never cloned and the TUI's scrollback offset is never moved.
    let screen = state.panes[&pane].parser.screen();
    let available_rows =
        u32::try_from(screen.retained_scrollback_rows()).map_err(|_| GridError::LimitExceeded)?;
    let actual_offset = offset_from_live_rows.min(available_rows);
    let count = u32::from(count).min(actual_offset + u32::from(version.size.0));
    let mut rows = Vec::with_capacity(count as usize);
    for row in 0..count {
        let (scrollback, source) = if row < actual_offset {
            ((actual_offset - row) as usize, 0)
        } else {
            (0, (row - actual_offset) as u16)
        };
        rows.push(screen_row(
            screen,
            scrollback,
            source,
            row as u16,
            version.size.1,
        )?);
    }
    drop(state);
    let response = GridServerMessage::HistoryPage(HistoryPage {
        request_id: request,
        pane_id: pane as u64,
        grid_epoch: version.grid,
        history_epoch: version.history,
        revision: version.revision,
        actual_offset,
        available_rows,
        cols: version.size.1,
        rows,
    });
    // Preflight the complete outer frame before touching the socket.
    // Oversized atomic pages get a structured retryable rejection.
    grid::write_frame(
        &mut io::sink(),
        &ServerMsg::Grid(Box::new(response.clone())),
        limits.frame_bytes,
    )
    .map_err(|_| GridError::LimitExceeded)?;
    Ok(response)
}
