//! Push the controller state into the Slint `AppState` global.
use super::app::App;
use super::caret::{Caret, CaretCell, CaretState};
use super::geometry;
use super::grid;
use super::palette;
use super::selection::Selection;
use super::ui::{
    AgentVm, AppState, MainWindow, PaneVm, RecentVm, RunVm, SelVm, TabVm, WorkspaceVm,
};
use crate::desktop_model::ConnectionState;
use crate::desktop_protocol::{GridFrame, PaneState};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;

pub fn state_name(state: PaneState) -> &'static str {
    match state {
        PaneState::Idle => "idle",
        PaneState::Working => "working",
        PaneState::Blocked => "blocked",
        PaneState::Done => "done",
        PaneState::Unknown => "unknown",
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(rows)))
}

fn run_vm(run: grid::Run) -> RunVm {
    RunVm {
        row: i32::from(run.row),
        col: i32::from(run.col),
        cols: i32::from(run.cols),
        text: run.text.into(),
        fg: palette::color(run.fg),
        bg: palette::color(run.bg.unwrap_or(palette::DEFAULT_BG)),
        has_bg: run.bg.is_some(),
        bold: run.bold,
        italic: run.italic,
        underline: run.underline,
        symbol: run.symbol,
    }
}

/// Visible panes of the active tab, with their layout rectangle and pixel box. The box comes
/// from the same geometry as [`viewport`], so the grid the PTY was sized to always fits.
fn caret_name(caret: Caret) -> &'static str {
    match caret {
        Caret::Hidden => "hidden",
        Caret::Solid => "solid",
        Caret::Off => "off",
        Caret::Unfocused => "unfocused",
    }
}

/// The caret a pane draws this instant, and the cell it sits in. A focused pane blinks; an
/// unfocused one is steady. The cell is clamped to the pane's grid because vt100 allows the
/// cursor one past the last column while a wrap is pending.
pub fn caret(
    pane: &crate::desktop_protocol::PaneGrid,
    focused: bool,
    on: bool,
) -> (Caret, CaretCell) {
    let state = CaretState {
        row: pane.cursor.row,
        col: pane.cursor.col,
        visible: pane.cursor.visible,
        focused,
    };
    (state.draw(on), state.cell(pane.rows, pane.cols))
}

pub fn panes(
    frame: &GridFrame,
    cell: (f32, f32),
    on: bool,
    selection: Option<&Selection>,
) -> Vec<PaneVm> {
    let rects: Vec<_> = frame
        .layouts
        .iter()
        .filter(|rect| frame.active_tab.is_none_or(|t| rect.tab_id == t))
        .copied()
        .collect();
    let lanes = geometry::lanes(&rects);
    rects
        .iter()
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
            let (px, py, pw, ph) = geometry::pane_box(rect, lanes[&rect.pane_id], cell);
            let focused = frame.active_pane == Some(rect.pane_id);
            let (caret, cell) = caret(pane, focused, on);
            Some(PaneVm {
                pane_id: rect.pane_id as i32,
                row: i32::from(rect.row),
                col: i32::from(rect.col),
                rows: i32::from(rect.rows),
                cols: i32::from(rect.cols),
                title: title.into(),
                state: state_name(meta.map_or(PaneState::Unknown, |m| m.state)).into(),
                focused,
                autofocus: meta.is_some_and(|m| m.autofocus),
                cursor_row: i32::from(cell.row),
                cursor_col: i32::from(cell.col),
                cursor_visible: pane.cursor.visible,
                caret: caret_name(caret).into(),
                px,
                py,
                pw,
                ph,
                runs: model(grid::runs(pane).into_iter().map(run_vm).collect()),
                selection: model(
                    selection
                        .filter(|s| s.pane_id == rect.pane_id)
                        .map(|s| s.spans(pane.cols))
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(row, col, cols)| SelVm {
                            row: i32::from(row),
                            col: i32::from(col),
                            cols: i32::from(cols),
                        })
                        .collect(),
                ),
            })
        })
        .collect()
}

/// The cell grid that fits the given pixel area for the current layout.
pub fn viewport(frame: &GridFrame, area: (f32, f32), cell: (f32, f32)) -> (u16, u16) {
    let rects: Vec<_> = frame
        .layouts
        .iter()
        .filter(|rect| frame.active_tab.is_none_or(|t| rect.tab_id == t))
        .copied()
        .collect();
    geometry::fit(area, cell, geometry::deepest(&rects))
}

fn connection(c: ConnectionState) -> &'static str {
    match c {
        ConnectionState::Connecting => "connecting",
        ConnectionState::Connected => "connected",
        ConnectionState::Disconnected => "disconnected",
        ConnectionState::Unavailable => "unavailable",
    }
}

pub fn apply(ui: &MainWindow, app: &App) {
    let g = ui.global::<AppState>();
    let s = &app.state;
    g.set_zh(app.zh);
    g.set_connection(connection(s.connection).into());
    g.set_autofocus(if s.autofocus.is_empty() {
        "off".into()
    } else {
        SharedString::from(s.autofocus.as_str())
    });
    let notice = app
        .local_notice
        .clone()
        .or_else(|| s.notice.clone())
        .unwrap_or_default();
    g.set_notice(notice.into());
    g.set_rename_error(app.rename_error.clone().into());
    if app.rename_tab.is_none() && g.get_rename_open() && app.rename_error.is_empty() {
        g.set_rename_open(false);
    }
    g.set_agents(model(
        s.agents
            .iter()
            .map(|a| AgentVm {
                pane_id: a.pane_id as i32,
                tab_id: a.tab_id as i32,
                title: a.title.clone().into(),
                state: state_name(a.state).into(),
            })
            .collect(),
    ));
    g.set_recent(model(
        s.recent
            .iter()
            .take(12)
            .map(|r| RecentVm {
                id: r.id.clone().into(),
                title: r.title.clone().into(),
                detail: format!("{} · {}", r.agent, r.project).into(),
                pending: s.pending_resumes.contains(&r.id) || r.resume_unavailable.is_some(),
            })
            .collect(),
    ));
    let Some(frame) = s.frame.as_deref() else {
        g.set_panes(model(Vec::new()));
        return;
    };
    g.set_viewport_cols(i32::from(frame.viewport.cols));
    g.set_viewport_rows(i32::from(frame.viewport.rows));
    g.set_workspaces(model(
        frame
            .workspaces
            .iter()
            .map(|w| WorkspaceVm {
                workspace_id: w.workspace_id as i32,
                name: w.name.clone().into(),
                active: frame.active_workspace == Some(w.workspace_id),
            })
            .collect(),
    ));
    g.set_tabs(model(
        frame
            .tabs
            .iter()
            .filter(|t| frame.active_workspace.is_none_or(|w| t.workspace_id == w))
            .map(|t| TabVm {
                tab_id: t.tab_id as i32,
                title: t.title.clone().into(),
                state: state_name(t.state.unwrap_or(PaneState::Unknown)).into(),
                active: frame.active_tab == Some(t.tab_id),
            })
            .collect(),
    ));
    let cell = app.cell.unwrap_or((8.4, 18.0));
    // A focused pane blinks on the tick; an unfocused shell draws steady carets.
    g.set_caret_on(app.blink.on() && app.blink.running());
    g.set_panes(model(panes(
        frame,
        cell,
        g.get_caret_on(),
        app.selection.as_ref(),
    )));
}
