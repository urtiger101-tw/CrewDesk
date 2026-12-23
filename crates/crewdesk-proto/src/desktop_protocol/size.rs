//! Exact compact-JSON sizes of the bulk of a frame, counted from the values instead of
//! serialized: a 160x50 pane is about a megabyte of JSON, and both ends only need its size.
//!
//! The patterns below are serde_json's compact output with the values left out. Every DTO is
//! destructured without `..`, so a new field cannot be left uncounted.
use super::*;

/// Bytes of `text` as a JSON string, quotes and escapes included.
fn string_len(text: &str) -> usize {
    let escapes: usize = text
        .bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | 0x08 | b'\t' | b'\n' | 0x0c | b'\r' => 1,
            0x00..=0x1f => 5,
            _ => 0,
        })
        .sum();
    text.len() + escapes + 2
}

fn digits(value: u64) -> usize {
    value.checked_ilog10().map_or(1, |log| log as usize + 1)
}

fn bool_len(value: bool) -> usize {
    if value { 4 } else { 5 }
}

fn color_len(color: GridColor) -> usize {
    match color {
        GridColor::Default => r#""default""#.len(),
        GridColor::Indexed(index) => r#"{"indexed":}"#.len() + digits(index.into()),
        GridColor::Rgb(r, g, b) => {
            r#"{"rgb":[,,]}"#.len() + digits(r.into()) + digits(g.into()) + digits(b.into())
        }
    }
}

fn cell_len(cell: &GridCell) -> usize {
    let GridCell {
        text,
        width,
        fg,
        bg,
        attrs,
    } = cell;
    let GridAttrs {
        bold,
        dim,
        italic,
        underline,
        inverse,
    } = *attrs;
    r#"{"text":,"width":,"fg":,"bg":,"attrs":{"bold":,"dim":,"italic":,"underline":,"inverse":}}"#
        .len()
        + string_len(text)
        + digits((*width).into())
        + color_len(*fg)
        + color_len(*bg)
        + bool_len(bold)
        + bool_len(dim)
        + bool_len(italic)
        + bool_len(underline)
        + bool_len(inverse)
}

/// Compact-JSON bytes of `row`.
pub(super) fn row_len(row: &GridRow) -> usize {
    let GridRow {
        row,
        wrapped,
        cells,
    } = row;
    r#"{"row":,"wrapped":,"cells":[]}"#.len()
        + digits((*row).into())
        + bool_len(*wrapped)
        + cells.iter().map(cell_len).sum::<usize>()
        + cells.len().saturating_sub(1)
}

/// Compact-JSON bytes of `frame`, whose header is `header`; an error above `limit`.
pub(super) fn frame_len(
    frame: &GridFrame,
    header: &FrameHeader,
    limit: usize,
) -> Result<usize, GridError> {
    // The header is the frame without these two members and without each pane's rows.
    let GridFrame {
        daemon_epoch,
        view_revision,
        viewport: _,
        workspaces: _,
        tabs: _,
        pane_metadata: _,
        active_workspace: _,
        active_tab: _,
        active_pane: _,
        focus: _,
        layouts: _,
        panes,
    } = frame;
    let mut size = encoded_size(header, limit)?
        + r#""daemon_epoch":,"view_revision":,"#.len()
        + string_len(daemon_epoch)
        + digits(*view_revision);
    for pane in panes {
        let PaneGrid {
            pane_id: _,
            grid_epoch: _,
            revision: _,
            rows: _,
            cols: _,
            cursor: _,
            modes: _,
            history: _,
            row_data,
        } = pane;
        size += r#","row_data":[]"#.len()
            + row_data.iter().map(row_len).sum::<usize>()
            + row_data.len().saturating_sub(1);
    }
    if size > limit {
        return Err(GridError::LimitExceeded);
    }
    Ok(size)
}

#[cfg(test)]
#[path = "size_tests.rs"]
mod tests;
