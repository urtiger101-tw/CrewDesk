use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMeta {
    pub workspace_id: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabMeta {
    pub tab_id: u64,
    pub workspace_id: u64,
    pub title: String,
    /// Highest-urgency state across the tab, including hidden/zoomed panes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PaneState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneState {
    Idle,
    Working,
    Blocked,
    Done,
    #[default]
    Unknown,
}

/// Bounded display metadata only; never a transcript, command, or launch plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneMeta {
    pub pane_id: u64,
    pub title: String,
    pub agent: Option<String>,
    pub state: PaneState,
    pub autofocus: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusState {
    pub autofocus: bool,
    pub composition_pane: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneRect {
    pub pane_id: u64,
    pub tab_id: u64,
    pub row: u16,
    pub col: u16,
    pub rows: u16,
    pub cols: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridFrame {
    pub daemon_epoch: String,
    pub view_revision: u64,
    pub viewport: Viewport,
    pub workspaces: Vec<WorkspaceMeta>,
    pub tabs: Vec<TabMeta>,
    #[serde(default)]
    pub pane_metadata: Vec<PaneMeta>,
    pub active_workspace: Option<u64>,
    pub active_tab: Option<u64>,
    pub active_pane: Option<u64>,
    pub focus: FocusState,
    pub layouts: Vec<PaneRect>,
    pub panes: Vec<PaneGrid>,
}

/// Cell-free metadata permits a bounded transaction declaration before allocation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneHeader {
    pub pane_id: u64,
    pub grid_epoch: u64,
    pub revision: u64,
    pub rows: u16,
    pub cols: u16,
    pub cursor: GridCursor,
    pub modes: GridModes,
    pub history: HistoryInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameHeader {
    pub viewport: Viewport,
    pub workspaces: Vec<WorkspaceMeta>,
    pub tabs: Vec<TabMeta>,
    #[serde(default)]
    pub pane_metadata: Vec<PaneMeta>,
    pub active_workspace: Option<u64>,
    pub active_tab: Option<u64>,
    pub active_pane: Option<u64>,
    pub focus: FocusState,
    pub layouts: Vec<PaneRect>,
    pub panes: Vec<PaneHeader>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionKind {
    Full,
    Patch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotBegin {
    pub stream_id: u64,
    pub seq: u64,
    pub base_seq: Option<u64>,
    pub daemon_epoch: String,
    pub view_revision: u64,
    pub kind: TransactionKind,
    pub frame: FrameHeader,
    pub replaced_panes: Vec<u64>,
    pub removed_panes: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridSpan {
    pub pane_id: u64,
    pub row: u16,
    pub col: u16,
    pub wrapped: bool,
    pub cells: Vec<GridCell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotChunk {
    pub stream_id: u64,
    pub seq: u64,
    pub index: u32,
    pub spans: Vec<GridSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotEnd {
    pub stream_id: u64,
    pub seq: u64,
    pub chunks: u32,
    pub panes: u16,
    /// Number of transmitted cells, including all blank/continuation cells in fulls.
    pub cells: u64,
}

pub(super) fn validate_geometry(
    rows: u16,
    cols: u16,
    limits: &GridLimits,
) -> Result<(), GridError> {
    if rows == 0 || cols == 0 || rows > limits.max_rows || cols > limits.max_cols {
        Err(GridError::InvalidGeometry)
    } else {
        Ok(())
    }
}

pub(super) fn validate_cells(cells: &[GridCell], limits: &GridLimits) -> Result<(), GridError> {
    let mut continuation = false;
    for cell in cells {
        if cell.text.len() > usize::from(limits.max_cell_bytes) || cell.width > 2 {
            return Err(GridError::InvalidCell);
        }
        if continuation {
            if cell.width != 0 || !cell.text.is_empty() {
                return Err(GridError::InvalidWidePair);
            }
            continuation = false;
        } else if cell.width == 0 {
            return Err(GridError::InvalidWidePair);
        } else if cell.width == 2 {
            if cell.text.is_empty() {
                return Err(GridError::InvalidWidePair);
            }
            continuation = true;
        }
    }
    if continuation {
        Err(GridError::InvalidWidePair)
    } else {
        Ok(())
    }
}

pub(super) fn validate_pane(pane: &PaneGrid, limits: &GridLimits) -> Result<(), GridError> {
    validate_geometry(pane.rows, pane.cols, limits)?;
    if pane.cursor.row >= pane.rows
        || pane.cursor.col > pane.cols
        || pane.row_data.len() != usize::from(pane.rows)
    {
        return Err(GridError::InvalidGeometry);
    }
    for (index, row) in pane.row_data.iter().enumerate() {
        if usize::from(row.row) != index || row.cells.len() != usize::from(pane.cols) {
            return Err(GridError::InvalidGeometry);
        }
        validate_cells(&row.cells, limits)?;
    }
    Ok(())
}

impl GridFrame {
    pub fn validate(&self, limits: &GridLimits) -> Result<(), GridError> {
        self.validate_with_encoded_size(limits).map(|_| ())
    }

    /// Validate the frame and return its exact JSON size, excluding the wire envelope.
    /// The hub reuses this size to budget patches alongside the acknowledged frame.
    pub fn validate_with_encoded_size(&self, limits: &GridLimits) -> Result<usize, GridError> {
        limits.validate()?;
        let header = self.header();
        validate_header(&header, limits)?;
        bounded_string(&self.daemon_epoch)?;
        for pane in &self.panes {
            validate_pane(pane, limits)?;
        }
        let memory = frame_memory(&header)?;
        let encoded = size::frame_len(self, &header, limits.staging_bytes as usize)?;
        memory
            .checked_add(encoded)
            .filter(|size| *size <= limits.staging_bytes as usize)
            .ok_or(GridError::LimitExceeded)?;
        Ok(encoded)
    }

    pub(super) fn header(&self) -> FrameHeader {
        FrameHeader {
            viewport: self.viewport,
            workspaces: self.workspaces.clone(),
            tabs: self.tabs.clone(),
            pane_metadata: self.pane_metadata.clone(),
            active_workspace: self.active_workspace,
            active_tab: self.active_tab,
            active_pane: self.active_pane,
            focus: self.focus,
            layouts: self.layouts.clone(),
            panes: self
                .panes
                .iter()
                .map(|p| PaneHeader {
                    pane_id: p.pane_id,
                    grid_epoch: p.grid_epoch,
                    revision: p.revision,
                    rows: p.rows,
                    cols: p.cols,
                    cursor: p.cursor,
                    modes: p.modes,
                    history: p.history,
                })
                .collect(),
        }
    }
}

pub(super) fn validate_header(header: &FrameHeader, limits: &GridLimits) -> Result<(), GridError> {
    if header.viewport.rows == 0
        || header.viewport.cols == 0
        || header.panes.len() > usize::from(limits.max_panes)
        || header.workspaces.len() > MAX_METADATA_ITEMS
        || header.tabs.len() > MAX_METADATA_ITEMS
        || header.pane_metadata.len() > usize::from(limits.max_panes)
        || header.layouts.len() > usize::from(limits.max_panes)
    {
        return Err(GridError::LimitExceeded);
    }
    let mut workspace_ids = BTreeSet::new();
    for workspace in &header.workspaces {
        bounded_string(&workspace.name)?;
        if !workspace_ids.insert(workspace.workspace_id) {
            return Err(GridError::InvalidRequest);
        }
    }
    let mut tab_ids = BTreeSet::new();
    for tab in &header.tabs {
        bounded_string(&tab.title)?;
        if !workspace_ids.contains(&tab.workspace_id) || !tab_ids.insert(tab.tab_id) {
            return Err(GridError::InvalidRequest);
        }
    }
    let mut pane_ids = BTreeSet::new();
    for pane in &header.panes {
        validate_geometry(pane.rows, pane.cols, limits)?;
        if pane.cursor.row >= pane.rows
            || pane.cursor.col > pane.cols
            || !pane_ids.insert(pane.pane_id)
        {
            return Err(GridError::InvalidGeometry);
        }
    }
    let mut metadata_ids = BTreeSet::new();
    for metadata in &header.pane_metadata {
        if metadata.title.len() > MAX_METADATA_BYTES
            || metadata
                .agent
                .as_ref()
                .is_some_and(|agent| agent.len() > MAX_METADATA_BYTES)
        {
            return Err(GridError::LimitExceeded);
        }
        if metadata.title.chars().any(char::is_control)
            || metadata
                .agent
                .as_ref()
                .is_some_and(|agent| agent.is_empty() || agent.chars().any(char::is_control))
            || !metadata_ids.insert(metadata.pane_id)
        {
            return Err(GridError::InvalidRequest);
        }
        if !pane_ids.contains(&metadata.pane_id) {
            return Err(GridError::StaleTarget);
        }
    }
    let mut layout_ids = BTreeSet::new();
    for rect in &header.layouts {
        let pane = header
            .panes
            .iter()
            .find(|p| p.pane_id == rect.pane_id)
            .ok_or(GridError::InvalidGeometry)?;
        if !pane_ids.contains(&rect.pane_id)
            || !tab_ids.contains(&rect.tab_id)
            || !layout_ids.insert(rect.pane_id)
            || rect.rows != pane.rows
            || rect.cols != pane.cols
            || u32::from(rect.row) + u32::from(rect.rows) > u32::from(header.viewport.rows)
            || u32::from(rect.col) + u32::from(rect.cols) > u32::from(header.viewport.cols)
        {
            return Err(GridError::InvalidGeometry);
        }
    }
    if layout_ids != pane_ids {
        return Err(GridError::InvalidGeometry);
    }
    for (index, rect) in header.layouts.iter().enumerate() {
        if header.layouts[index + 1..].iter().any(|other| {
            other.tab_id == rect.tab_id
                && u32::from(rect.row) < u32::from(other.row) + u32::from(other.rows)
                && u32::from(other.row) < u32::from(rect.row) + u32::from(rect.rows)
                && u32::from(rect.col) < u32::from(other.col) + u32::from(other.cols)
                && u32::from(other.col) < u32::from(rect.col) + u32::from(rect.cols)
        }) {
            return Err(GridError::InvalidGeometry);
        }
    }
    if header
        .active_workspace
        .is_some_and(|id| !workspace_ids.contains(&id))
        || header.active_tab.is_some_and(|id| !tab_ids.contains(&id))
        || header.active_pane.is_some_and(|id| !pane_ids.contains(&id))
        || header
            .focus
            .composition_pane
            .is_some_and(|id| !pane_ids.contains(&id))
    {
        return Err(GridError::StaleTarget);
    }
    Ok(())
}

// Include actual in-memory cells/coverage plus wire bytes, rather than treating
// compact empty-cell JSON as the full cost of a staged cloned frame.
pub(super) fn frame_memory(header: &FrameHeader) -> Result<usize, GridError> {
    // Begin retains its declaration while Frame owns a separate metadata copy.
    let mut bytes = std::mem::size_of::<GridFrame>()
        + std::mem::size_of::<SnapshotBegin>()
        + header.layouts.len() * std::mem::size_of::<PaneRect>() * 2
        + header.panes.len()
            * (std::mem::size_of::<PaneGrid>() + std::mem::size_of::<PaneHeader>() + 16);
    for workspace in &header.workspaces {
        bytes = bytes
            .checked_add((std::mem::size_of::<WorkspaceMeta>() + workspace.name.len()) * 2)
            .ok_or(GridError::LimitExceeded)?;
    }
    for tab in &header.tabs {
        bytes = bytes
            .checked_add((std::mem::size_of::<TabMeta>() + tab.title.len()) * 2)
            .ok_or(GridError::LimitExceeded)?;
    }
    for metadata in &header.pane_metadata {
        bytes = bytes
            .checked_add(
                (std::mem::size_of::<PaneMeta>()
                    + metadata.title.len()
                    + metadata.agent.as_ref().map_or(0, String::len))
                    * 2,
            )
            .ok_or(GridError::LimitExceeded)?;
    }
    for pane in &header.panes {
        let cells = usize::from(pane.rows) * usize::from(pane.cols);
        bytes = bytes
            .checked_add(cells * (std::mem::size_of::<GridCell>() + 1))
            .and_then(|n| {
                n.checked_add(usize::from(pane.rows) * (std::mem::size_of::<GridRow>() + 2))
            })
            .ok_or(GridError::LimitExceeded)?;
    }
    Ok(bytes)
}
