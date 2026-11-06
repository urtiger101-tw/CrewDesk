//! Visible panes of the active tab as plain data, plus status names both shells show.
use super::grid::{self, Run};
use crate::desktop_model::ConnectionState;
use crate::desktop_protocol::{GridFrame, PaneState};

#[derive(Clone, Debug, PartialEq)]
pub struct PaneView {
    pub pane_id: u64,
    pub row: u16,
    pub col: u16,
    pub rows: u16,
    pub cols: u16,
    pub title: String,
    pub state: &'static str,
    pub focused: bool,
    pub autofocus: bool,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub revision: u64,
    pub runs: Vec<Run>,
}

pub fn state_name(state: PaneState) -> &'static str {
    match state {
        PaneState::Idle => "idle",
        PaneState::Working => "working",
        PaneState::Blocked => "blocked",
        PaneState::Done => "done",
        PaneState::Unknown => "unknown",
    }
}

pub fn connection_name(c: ConnectionState) -> &'static str {
    match c {
        ConnectionState::Connecting => "connecting",
        ConnectionState::Connected => "connected",
        ConnectionState::Disconnected => "disconnected",
        ConnectionState::Unavailable => "unavailable",
    }
}

/// Visible panes of the active tab, with their layout rectangle in grid cells.
pub fn panes(frame: &GridFrame) -> Vec<PaneView> {
    frame
        .layouts
        .iter()
        .filter(|rect| frame.active_tab.is_none_or(|t| rect.tab_id == t))
        .filter_map(|rect| {
            let pane = frame.panes.iter().find(|p| p.pane_id == rect.pane_id)?;
            let meta = frame
                .pane_metadata
                .iter()
                .find(|m| m.pane_id == rect.pane_id);
            let title = meta.map_or_else(
                || format!("p{}", rect.pane_id),
                |m| match &m.agent {
                    Some(agent) if !m.title.contains(agent.as_str()) => {
                        format!("{} · {agent}", m.title)
                    }
                    _ => m.title.clone(),
                },
            );
            Some(PaneView {
                pane_id: rect.pane_id,
                row: rect.row,
                col: rect.col,
                rows: rect.rows,
                cols: rect.cols,
                title,
                state: state_name(meta.map_or(PaneState::Unknown, |m| m.state)),
                focused: frame.active_pane == Some(rect.pane_id),
                autofocus: meta.is_some_and(|m| m.autofocus),
                cursor_row: pane.cursor.row,
                cursor_col: pane.cursor.col,
                cursor_visible: pane.cursor.visible,
                revision: pane.revision,
                runs: grid::runs(pane),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_frame_shows_both_panes_of_the_active_tab() {
        let views = panes(&super::super::sample::sample_frame());
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].title, "builder · codex");
        assert!(views[0].focused && views[0].autofocus);
        assert_eq!((views[1].col, views[1].state), (60, "blocked"));
        assert!(!views[0].runs.is_empty());
    }
}
