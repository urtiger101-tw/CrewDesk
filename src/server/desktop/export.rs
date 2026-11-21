//! Grid export: vt100 screen state into the wire DTOs.
//!
//! Export reads the live screen through offset-taking accessors, so it runs under the state
//! lock without cloning the retained history and never moves the TUI's scrollback offset.
use crate::server::desktop::*;
pub(super) fn modes(screen: &vt100::Screen) -> GridModes {
    GridModes {
        alternate_screen: screen.alternate_screen(),
        application_cursor: screen.application_cursor(),
        application_keypad: screen.application_keypad(),
        bracketed_paste: screen.bracketed_paste(),
        mouse_protocol: match screen.mouse_protocol_mode() {
            vt100::MouseProtocolMode::None => MouseProtocol::None,
            vt100::MouseProtocolMode::Press => MouseProtocol::Press,
            vt100::MouseProtocolMode::PressRelease => MouseProtocol::PressRelease,
            vt100::MouseProtocolMode::ButtonMotion => MouseProtocol::ButtonMotion,
            vt100::MouseProtocolMode::AnyMotion => MouseProtocol::AnyMotion,
        },
        mouse_encoding: match screen.mouse_protocol_encoding() {
            vt100::MouseProtocolEncoding::Default => MouseEncoding::Default,
            vt100::MouseProtocolEncoding::Utf8 => MouseEncoding::Utf8,
            vt100::MouseProtocolEncoding::Sgr => MouseEncoding::Sgr,
        },
    }
}

fn grid_cell(cell: &vt100::Cell) -> GridCell {
    let color = |value| match value {
        vt100::Color::Default => GridColor::Default,
        vt100::Color::Idx(index) => GridColor::Indexed(index),
        vt100::Color::Rgb(r, g, b) => GridColor::Rgb(r, g, b),
    };
    GridCell {
        text: cell.contents().into(),
        width: if cell.is_wide_continuation() {
            0
        } else if cell.is_wide() {
            2
        } else {
            1
        },
        fg: color(cell.fgcolor()),
        bg: color(cell.bgcolor()),
        attrs: GridAttrs {
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
            inverse: cell.inverse(),
        },
    }
}

/// Visible row `source` of `screen` as it shows with its scrollback position at
/// `scrollback`, exported as wire row `row`. The screen's own position is not read or moved.
pub(super) fn screen_row(
    screen: &vt100::Screen,
    scrollback: usize,
    source: u16,
    row: u16,
    cols: u16,
) -> Result<GridRow, GridError> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    for col in 0..cols {
        let cell = screen
            .cell_at(scrollback, source, col)
            .ok_or(GridError::InvalidGeometry)?;
        cells.push(grid_cell(cell));
    }
    Ok(GridRow {
        row,
        wrapped: screen.row_wrapped_at(scrollback, source),
        cells,
    })
}

/// One pane's grid as a viewer scrolled `scroll` rows above live sees it.
pub(super) fn export_pane(
    screen: &vt100::Screen,
    id: usize,
    version: PaneVersion,
    scroll: u32,
) -> Result<PaneGrid, GridError> {
    let (rows, cols) = screen.size();
    let available_rows =
        u32::try_from(screen.retained_scrollback_rows()).map_err(|_| GridError::LimitExceeded)?;
    let (row, col) = screen.cursor_position();
    let offset = scroll.min(available_rows) as usize;
    Ok(PaneGrid {
        pane_id: id as u64,
        grid_epoch: version.grid,
        revision: version.revision,
        rows,
        cols,
        cursor: GridCursor {
            row,
            col,
            visible: scroll == 0 && !screen.hide_cursor(),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: modes(screen),
        history: HistoryInfo {
            epoch: version.history,
            available_rows,
        },
        row_data: (0..rows)
            .map(|row| screen_row(screen, offset, row, row, cols))
            .collect::<Result<_, _>>()?,
    })
}

/// The export this module did before the offset accessors: clone the whole screen, move the
/// clone's scrollback position and read its visible rows. Kept as the reference that
/// `export_pane` must match.
#[cfg(test)]
pub(super) fn export_pane_by_clone(
    mut screen: vt100::Screen,
    id: usize,
    version: PaneVersion,
    scroll: u32,
) -> Result<PaneGrid, GridError> {
    let (rows, cols) = screen.size();
    let available_rows =
        u32::try_from(screen.retained_scrollback_rows()).map_err(|_| GridError::LimitExceeded)?;
    screen.set_scrollback(0);
    let (row, col) = screen.cursor_position();
    let terminal_modes = modes(&screen);
    screen.set_scrollback(scroll.min(available_rows) as usize);
    let row_data = (0..rows)
        .map(|row| {
            let cells = (0..cols)
                .map(|col| {
                    screen
                        .cell(row, col)
                        .map(grid_cell)
                        .ok_or(GridError::InvalidGeometry)
                })
                .collect::<Result<_, _>>()?;
            Ok(GridRow {
                row,
                wrapped: screen.row_wrapped(row),
                cells,
            })
        })
        .collect::<Result<_, GridError>>()?;
    Ok(PaneGrid {
        pane_id: id as u64,
        grid_epoch: version.grid,
        revision: version.revision,
        rows,
        cols,
        cursor: GridCursor {
            row,
            col,
            visible: scroll == 0 && !screen.hide_cursor(),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: terminal_modes,
        history: HistoryInfo {
            epoch: version.history,
            available_rows,
        },
        row_data,
    })
}
