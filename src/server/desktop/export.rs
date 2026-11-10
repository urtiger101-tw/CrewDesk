//! Grid export: vt100 screen state into the wire DTOs.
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

pub(super) fn screen_row(
    screen: &vt100::Screen,
    source: u16,
    row: u16,
    cols: u16,
) -> Result<GridRow, GridError> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    for col in 0..cols {
        let cell = screen.cell(source, col).ok_or(GridError::InvalidGeometry)?;
        let color = |value| match value {
            vt100::Color::Default => GridColor::Default,
            vt100::Color::Idx(index) => GridColor::Indexed(index),
            vt100::Color::Rgb(r, g, b) => GridColor::Rgb(r, g, b),
        };
        cells.push(GridCell {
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
        });
    }
    Ok(GridRow {
        row,
        wrapped: screen.row_wrapped(source),
        cells,
    })
}

pub(super) fn export_pane(mut pane: CapturedPane) -> Result<PaneGrid, GridError> {
    let (rows, cols) = pane.screen.size();
    let available_rows = u32::try_from(pane.screen.retained_scrollback_rows())
        .map_err(|_| GridError::LimitExceeded)?;
    pane.screen.set_scrollback(0);
    let (row, col) = pane.screen.cursor_position();
    let terminal_modes = modes(&pane.screen);
    pane.screen
        .set_scrollback(pane.scroll.min(available_rows) as usize);
    Ok(PaneGrid {
        pane_id: pane.id as u64,
        grid_epoch: pane.version.grid,
        revision: pane.version.revision,
        rows,
        cols,
        cursor: GridCursor {
            row,
            col,
            visible: pane.scroll == 0 && !pane.screen.hide_cursor(),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: terminal_modes,
        history: HistoryInfo {
            epoch: pane.version.history,
            available_rows,
        },
        row_data: (0..rows)
            .map(|row| screen_row(&pane.screen, row, row, cols))
            .collect::<Result<_, _>>()?,
    })
}
