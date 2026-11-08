//! Push the controller state into the Slint `AppState` global.
use super::app::App;
use super::grid;
use super::palette;
use super::ui::{AgentVm, AppState, MainWindow, PaneVm, RecentVm, RunVm, TabVm, WorkspaceVm};
use crate::desktop_protocol::PaneState;
use crate::desktop_view::panes::{PaneView, connection_name, panes, state_name};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;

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
    }
}

fn pane_vm(p: PaneView) -> PaneVm {
    PaneVm {
        pane_id: p.pane_id as i32,
        row: i32::from(p.row),
        col: i32::from(p.col),
        rows: i32::from(p.rows),
        cols: i32::from(p.cols),
        title: p.title.into(),
        state: p.state.into(),
        focused: p.focused,
        autofocus: p.autofocus,
        cursor_row: i32::from(p.cursor_row),
        cursor_col: i32::from(p.cursor_col),
        cursor_visible: p.cursor_visible,
        runs: model(p.runs.into_iter().map(run_vm).collect()),
    }
}

pub fn apply(ui: &MainWindow, app: &App) {
    let g = ui.global::<AppState>();
    let s = &app.state;
    g.set_zh(app.zh);
    g.set_connection(connection_name(s.connection).into());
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
    g.set_panes(model(panes(frame).into_iter().map(pane_vm).collect()));
}
