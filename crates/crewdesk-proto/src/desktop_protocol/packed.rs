//! Compact forms of the snapshot messages, sent only to clients that enabled `compact`.
//!
//! A cell in a plain chunk is about 130 bytes of JSON whatever it holds, and every plain
//! Begin repeats the workspace, tab and pane lists. Here cells travel as runs of one style,
//! and a patch leaves out whatever equals the frame the client acknowledged. Unpacking
//! rebuilds the plain DTOs, so the receiver validates and applies both forms alike.
use super::*;
use serde::{Deserialize, Serialize};

const BOLD: u8 = 1;
const DIM: u8 = 2;
const ITALIC: u8 = 4;
const UNDERLINE: u8 = 8;
const INVERSE: u8 = 16;

fn is_default_color(color: &GridColor) -> bool {
    *color == GridColor::Default
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Consecutive cells of one style. Exactly one of `narrow`, `wide`, `blank` and `cell` is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellRun {
    #[serde(rename = "f", default, skip_serializing_if = "is_default_color")]
    pub fg: GridColor,
    #[serde(rename = "b", default, skip_serializing_if = "is_default_color")]
    pub bg: GridColor,
    /// Bits: bold 1, dim 2, italic 4, underline 8, inverse 16.
    #[serde(rename = "a", default, skip_serializing_if = "is_zero")]
    pub attrs: u8,
    /// One narrow cell per character.
    #[serde(rename = "t", default, skip_serializing_if = "Option::is_none")]
    pub narrow: Option<String>,
    /// One wide cell per character, each followed by its default continuation cell.
    #[serde(rename = "d", default, skip_serializing_if = "Option::is_none")]
    pub wide: Option<String>,
    /// This many empty narrow cells.
    #[serde(rename = "n", default, skip_serializing_if = "Option::is_none")]
    pub blank: Option<u16>,
    /// One cell with exactly this text and `width`.
    #[serde(rename = "c", default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(rename = "w", default, skip_serializing_if = "is_zero")]
    pub width: u8,
}

/// The terminal writes a wide character's second cell with no text and no style.
fn continuation() -> GridCell {
    GridCell {
        width: 0,
        ..GridCell::default()
    }
}

/// The only character of `text`, if it holds exactly one.
fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn pack_cells(cells: &[GridCell]) -> Vec<CellRun> {
    let mut runs: Vec<CellRun> = Vec::new();
    let mut index = 0;
    while index < cells.len() {
        let cell = &cells[index];
        let attrs = (u8::from(cell.attrs.bold) * BOLD)
            | (u8::from(cell.attrs.dim) * DIM)
            | (u8::from(cell.attrs.italic) * ITALIC)
            | (u8::from(cell.attrs.underline) * UNDERLINE)
            | (u8::from(cell.attrs.inverse) * INVERSE);
        let paired = cell.width == 2 && cells.get(index + 1) == Some(&continuation());
        let character = single(&cell.text);
        index += if paired && character.is_some() { 2 } else { 1 };
        let last = runs
            .last_mut()
            .filter(|run| run.fg == cell.fg && run.bg == cell.bg && run.attrs == attrs);
        let mut run = CellRun {
            fg: cell.fg,
            bg: cell.bg,
            attrs,
            ..CellRun::default()
        };
        match character {
            Some(character) if cell.width == 1 => match last.and_then(|run| run.narrow.as_mut()) {
                Some(text) => text.push(character),
                None => {
                    run.narrow = Some(character.into());
                    runs.push(run);
                }
            },
            Some(character) if paired => match last.and_then(|run| run.wide.as_mut()) {
                Some(text) => text.push(character),
                None => {
                    run.wide = Some(character.into());
                    runs.push(run);
                }
            },
            _ if cell.width == 1 && cell.text.is_empty() => {
                match last.and_then(|run| run.blank.as_mut()) {
                    Some(count) if *count < u16::MAX => *count += 1,
                    _ => {
                        run.blank = Some(1);
                        runs.push(run);
                    }
                }
            }
            _ => {
                run.cell = Some(cell.text.clone());
                run.width = cell.width;
                runs.push(run);
            }
        }
    }
    runs
}

/// Expand `runs` to at most `limit` cells; the count is checked before cells are built.
fn unpack_cells(runs: Vec<CellRun>, limit: usize) -> Result<Vec<GridCell>, GridError> {
    let mut cells = Vec::new();
    for run in runs {
        let style = GridCell {
            text: String::new(),
            width: 1,
            fg: run.fg,
            bg: run.bg,
            attrs: GridAttrs {
                bold: run.attrs & BOLD != 0,
                dim: run.attrs & DIM != 0,
                italic: run.attrs & ITALIC != 0,
                underline: run.attrs & UNDERLINE != 0,
                inverse: run.attrs & INVERSE != 0,
            },
        };
        let room = limit - cells.len();
        let fits = |count: usize| {
            if count <= room {
                Ok(())
            } else {
                Err(GridError::InvalidGeometry)
            }
        };
        match (run.narrow, run.wide, run.blank, run.cell) {
            (Some(text), None, None, None) => {
                fits(text.chars().count())?;
                cells.extend(text.chars().map(|character| GridCell {
                    text: character.into(),
                    ..style.clone()
                }));
            }
            (None, Some(text), None, None) => {
                fits(text.chars().count().saturating_mul(2))?;
                for character in text.chars() {
                    cells.push(GridCell {
                        text: character.into(),
                        width: 2,
                        ..style.clone()
                    });
                    cells.push(continuation());
                }
            }
            (None, None, Some(count), None) => {
                fits(usize::from(count))?;
                cells.resize(cells.len() + usize::from(count), style);
            }
            (None, None, None, Some(text)) => {
                fits(1)?;
                cells.push(GridCell {
                    text,
                    width: run.width,
                    ..style
                });
            }
            _ => return Err(GridError::InvalidCell),
        }
    }
    Ok(cells)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedSpan {
    #[serde(rename = "p")]
    pub pane_id: u64,
    #[serde(rename = "r")]
    pub row: u16,
    #[serde(rename = "c", default, skip_serializing_if = "is_zero")]
    pub col: u16,
    #[serde(rename = "w", default, skip_serializing_if = "is_zero")]
    pub wrapped: bool,
    #[serde(rename = "x", default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<CellRun>,
}

impl PackedSpan {
    pub(super) fn pack(span: &GridSpan) -> Self {
        Self {
            pane_id: span.pane_id,
            row: span.row,
            col: span.col,
            wrapped: span.wrapped,
            runs: pack_cells(&span.cells),
        }
    }

    pub(super) fn unpack(self, max_cells: usize) -> Result<GridSpan, GridError> {
        Ok(GridSpan {
            pane_id: self.pane_id,
            row: self.row,
            col: self.col,
            wrapped: self.wrapped,
            cells: unpack_cells(self.runs, max_cells)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedChunk {
    pub stream_id: u64,
    pub seq: u64,
    pub index: u32,
    pub spans: Vec<PackedSpan>,
}

/// A pane of a packed Begin: the ID alone when its header equals the acknowledged one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PackedPane {
    Kept(u64),
    Header(PaneHeader),
}

/// [`SnapshotBegin`] without what the acknowledged frame already says. Every omitted member
/// is restored from that frame; a Full omits none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedBegin {
    pub stream_id: u64,
    pub seq: u64,
    pub base_seq: Option<u64>,
    pub daemon_epoch: String,
    pub view_revision: u64,
    pub kind: TransactionKind,
    pub viewport: Viewport,
    pub active_workspace: Option<u64>,
    pub active_tab: Option<u64>,
    pub active_pane: Option<u64>,
    pub focus: FocusState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<Vec<WorkspaceMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Vec<TabMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_metadata: Option<Vec<PaneMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layouts: Option<Vec<PaneRect>>,
    pub panes: Vec<PackedPane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaced_panes: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_panes: Vec<u64>,
    /// The sender's note of the receiver's memory cost for the whole header; never sent.
    #[serde(skip)]
    pub(super) declared_memory: usize,
}

fn pane_header(pane: &PaneGrid) -> PaneHeader {
    PaneHeader {
        pane_id: pane.pane_id,
        grid_epoch: pane.grid_epoch,
        revision: pane.revision,
        rows: pane.rows,
        cols: pane.cols,
        cursor: pane.cursor,
        modes: pane.modes,
        history: pane.history,
    }
}

impl PackedBegin {
    /// `previous` is the acknowledged frame of a patch, `None` for a Full.
    pub(super) fn pack(
        begin: SnapshotBegin,
        previous: Option<&GridFrame>,
    ) -> Result<Self, GridError> {
        let declared_memory = frame_memory(&begin.frame)?;
        let header = begin.frame;
        let panes = header
            .panes
            .into_iter()
            .map(|pane| {
                let kept = !begin.replaced_panes.contains(&pane.pane_id)
                    && previous.is_some_and(|frame| {
                        frame
                            .panes
                            .iter()
                            .any(|old| old.pane_id == pane.pane_id && pane_header(old) == pane)
                    });
                if kept {
                    PackedPane::Kept(pane.pane_id)
                } else {
                    PackedPane::Header(pane)
                }
            })
            .collect();
        fn changed<T: PartialEq>(next: Vec<T>, previous: Option<&Vec<T>>) -> Option<Vec<T>> {
            (previous != Some(&next)).then_some(next)
        }
        Ok(Self {
            stream_id: begin.stream_id,
            seq: begin.seq,
            base_seq: begin.base_seq,
            daemon_epoch: begin.daemon_epoch,
            view_revision: begin.view_revision,
            kind: begin.kind,
            viewport: header.viewport,
            active_workspace: header.active_workspace,
            active_tab: header.active_tab,
            active_pane: header.active_pane,
            focus: header.focus,
            workspaces: changed(header.workspaces, previous.map(|f| &f.workspaces)),
            tabs: changed(header.tabs, previous.map(|f| &f.tabs)),
            pane_metadata: changed(header.pane_metadata, previous.map(|f| &f.pane_metadata)),
            layouts: changed(header.layouts, previous.map(|f| &f.layouts)),
            panes,
            replaced_panes: begin.replaced_panes,
            removed_panes: begin.removed_panes,
            declared_memory,
        })
    }

    /// Restore the omitted members from `current`, the frame the receiver holds. Only a
    /// patch may omit any; the caller then checks it as it does a plain Begin.
    pub(super) fn unpack(
        self,
        current: Option<&GridFrame>,
        max_panes: u16,
    ) -> Result<SnapshotBegin, GridError> {
        let base = current.filter(|_| self.kind == TransactionKind::Patch);
        fn restore<T: Clone>(
            sent: Option<Vec<T>>,
            held: Option<&Vec<T>>,
        ) -> Result<Vec<T>, GridError> {
            sent.or_else(|| held.cloned()).ok_or(GridError::WrongBase)
        }
        // Bounds the lookups below; the caller validates the restored header.
        if self.panes.len() > usize::from(max_panes) {
            return Err(GridError::LimitExceeded);
        }
        let panes = self
            .panes
            .into_iter()
            .map(|pane| match pane {
                PackedPane::Header(header) => Ok(header),
                PackedPane::Kept(id) => base
                    .and_then(|frame| frame.panes.iter().find(|old| old.pane_id == id))
                    .map(pane_header)
                    .ok_or(GridError::WrongBase),
            })
            .collect::<Result<_, _>>()?;
        Ok(SnapshotBegin {
            stream_id: self.stream_id,
            seq: self.seq,
            base_seq: self.base_seq,
            daemon_epoch: self.daemon_epoch,
            view_revision: self.view_revision,
            kind: self.kind,
            frame: FrameHeader {
                viewport: self.viewport,
                workspaces: restore(self.workspaces, base.map(|f| &f.workspaces))?,
                tabs: restore(self.tabs, base.map(|f| &f.tabs))?,
                pane_metadata: restore(self.pane_metadata, base.map(|f| &f.pane_metadata))?,
                active_workspace: self.active_workspace,
                active_tab: self.active_tab,
                active_pane: self.active_pane,
                focus: self.focus,
                layouts: restore(self.layouts, base.map(|f| &f.layouts))?,
                panes,
            },
            replaced_panes: self.replaced_panes,
            removed_panes: self.removed_panes,
        })
    }
}

#[cfg(test)]
#[path = "packed_tests.rs"]
mod tests;
