use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridAttrs {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCell {
    pub text: String,
    /// Authoritative daemon width: 0 continuation, 1 narrow/blank, 2 wide leader.
    pub width: u8,
    pub fg: GridColor,
    pub bg: GridColor,
    pub attrs: GridAttrs,
}

impl Default for GridCell {
    fn default() -> Self {
        Self {
            text: String::new(),
            width: 1,
            fg: GridColor::Default,
            bg: GridColor::Default,
            attrs: GridAttrs::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridRow {
    pub row: u16,
    pub wrapped: bool,
    pub cells: Vec<GridCell>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCursor {
    pub row: u16,
    /// `cols` is allowed for vt100's deferred wrap; clamp only when painting.
    pub col: u16,
    pub visible: bool,
    /// Client policy; not a parsed DECSCUSR claim.
    pub shape: CursorShape,
    pub blink: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseProtocol {
    #[default]
    None,
    Press,
    PressRelease,
    ButtonMotion,
    AnyMotion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseEncoding {
    #[default]
    Default,
    Utf8,
    Sgr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridModes {
    pub alternate_screen: bool,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub bracketed_paste: bool,
    pub mouse_protocol: MouseProtocol,
    pub mouse_encoding: MouseEncoding,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryInfo {
    pub epoch: u64,
    pub available_rows: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneGrid {
    pub pane_id: u64,
    pub grid_epoch: u64,
    pub revision: u64,
    pub rows: u16,
    pub cols: u16,
    pub cursor: GridCursor,
    pub modes: GridModes,
    pub history: HistoryInfo,
    pub row_data: Vec<GridRow>,
}

fn grid_color(color: vt100::Color) -> GridColor {
    match color {
        vt100::Color::Default => GridColor::Default,
        vt100::Color::Idx(i) => GridColor::Indexed(i),
        vt100::Color::Rgb(r, g, b) => GridColor::Rgb(r, g, b),
    }
}

fn screen_row(
    screen: &vt100::Screen,
    source_row: u16,
    row: u16,
    cols: u16,
) -> Result<GridRow, GridError> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    for col in 0..cols {
        let cell = screen
            .cell(source_row, col)
            .ok_or(GridError::InvalidGeometry)?;
        cells.push(GridCell {
            text: cell.contents().into(),
            width: if cell.is_wide_continuation() {
                0
            } else if cell.is_wide() {
                2
            } else {
                1
            },
            fg: grid_color(cell.fgcolor()),
            bg: grid_color(cell.bgcolor()),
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
        wrapped: screen.row_wrapped(source_row),
        cells,
    })
}

/// Clone before changing scrollback; never mutate the shared TUI/copy offset.
pub fn pane_from_screen(
    pane_id: u64,
    grid_epoch: u64,
    revision: u64,
    history_epoch: u64,
    screen: &vt100::Screen,
) -> Result<PaneGrid, GridError> {
    let (rows, cols) = screen.size();
    validate_geometry(rows, cols, &GridLimits::default())?;
    let mut live = screen.clone();
    live.set_scrollback(usize::MAX);
    let available_rows = u32::try_from(live.scrollback()).map_err(|_| GridError::LimitExceeded)?;
    live.set_scrollback(0);
    let (row, col) = live.cursor_position();
    let pane = PaneGrid {
        pane_id,
        grid_epoch,
        revision,
        rows,
        cols,
        cursor: GridCursor {
            row,
            col,
            visible: !live.hide_cursor(),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: GridModes {
            alternate_screen: live.alternate_screen(),
            application_cursor: live.application_cursor(),
            application_keypad: live.application_keypad(),
            bracketed_paste: live.bracketed_paste(),
            mouse_protocol: match live.mouse_protocol_mode() {
                vt100::MouseProtocolMode::None => MouseProtocol::None,
                vt100::MouseProtocolMode::Press => MouseProtocol::Press,
                vt100::MouseProtocolMode::PressRelease => MouseProtocol::PressRelease,
                vt100::MouseProtocolMode::ButtonMotion => MouseProtocol::ButtonMotion,
                vt100::MouseProtocolMode::AnyMotion => MouseProtocol::AnyMotion,
            },
            mouse_encoding: match live.mouse_protocol_encoding() {
                vt100::MouseProtocolEncoding::Default => MouseEncoding::Default,
                vt100::MouseProtocolEncoding::Utf8 => MouseEncoding::Utf8,
                vt100::MouseProtocolEncoding::Sgr => MouseEncoding::Sgr,
            },
        },
        history: HistoryInfo {
            epoch: history_epoch,
            available_rows,
        },
        row_data: (0..rows)
            .map(|r| screen_row(&live, r, r, cols))
            .collect::<Result<_, _>>()?,
    };
    validate_pane(&pane, &GridLimits::default())?;
    Ok(pane)
}

/// A bounded independent history page; the caller checks the requested history epoch.
pub fn history_page_from_screen(
    request_id: u64,
    pane: &PaneGrid,
    screen: &vt100::Screen,
    offset: u32,
    count: u16,
    limits: &GridLimits,
) -> Result<HistoryPage, GridError> {
    if count == 0 || count > limits.max_history_rows || screen.size() != (pane.rows, pane.cols) {
        return Err(GridError::InvalidRequest);
    }
    let mut view = screen.clone();
    view.set_scrollback(usize::MAX);
    let available_rows = u32::try_from(view.scrollback()).map_err(|_| GridError::LimitExceeded)?;
    let actual_offset = offset.min(available_rows);
    let count = u32::from(count).min(actual_offset + u32::from(pane.rows));
    let mut rows = Vec::with_capacity(count as usize);
    for row in 0..count {
        let source_row = if row < actual_offset {
            view.set_scrollback((actual_offset - row) as usize);
            0
        } else {
            view.set_scrollback(0);
            (row - actual_offset) as u16
        };
        rows.push(screen_row(&view, source_row, row as u16, pane.cols)?);
    }
    let page = HistoryPage {
        request_id,
        pane_id: pane.pane_id,
        grid_epoch: pane.grid_epoch,
        history_epoch: pane.history.epoch,
        revision: pane.revision,
        actual_offset,
        available_rows,
        cols: pane.cols,
        rows,
    };
    // History pages are atomic; callers requesting a smaller page can retry on this limit.
    encoded_size(
        &GridServerMessage::HistoryPage(page.clone()),
        limits.frame_bytes as usize - ENVELOPE_RESERVE,
    )?;
    Ok(page)
}
