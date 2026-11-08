//! Left glass rail: workspaces, layouts, agents and recent sessions. Split out of
//! `chrome.rs`; it shares that module's spacing constants and clip helpers.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::chrome::{
    AGENT_H, CHIP_GAP, CHIP_H, CONTROL_H, HEADER_H, HEADER_SIZE, RECENT_H, REFRESH_H, REFRESH_W,
    ROW_GAP, SECTION_GAP, SIDEBAR_PAD, WORKSPACE_H, fits, visible,
};
use super::model::{AgentModel, ChromeModel, RecentModel, WorkspaceModel};
use super::paint::{self, TextSpec};
use super::theme::state_color;
use super::view::state_name;
use crate::desktop_protocol::PaneState;

#[derive(Clone, Copy, Debug)]
struct Column {
    x: f32,
    w: f32,
    clip: [f32; 4],
}

/// Left glass rail: workspaces, layouts, agents and recent sessions.
pub fn sidebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let col = Column {
        x: rect[0] + SIDEBAR_PAD,
        w: (rect[2] - 2.0 * SIDEBAR_PAD).max(0.0),
        clip: rect,
    };
    let mut y = rect[1] + SIDEBAR_PAD;
    y = workspaces_section(canvas, col, y, &model.workspaces);
    y = layout_section(canvas, col, y);
    y = agents_section(canvas, col, y, &model.agents);
    let bottom = rect[1] + rect[3] - SIDEBAR_PAD;
    recent_section(canvas, col, y, bottom, model);
    paint::pop_clip(canvas.scene);
}

/// Section header; returns the y where its first row starts.
fn section_header(canvas: &mut Canvas<'_>, col: Column, y: f32, text: &str) -> f32 {
    let color = canvas.theme.colors.muted_foreground;
    let spec = TextSpec::ui(HEADER_SIZE).bold();
    canvas.label([col.x, y, col.w, HEADER_H], text, spec, color);
    y + HEADER_H + ROW_GAP
}

/// Ends a section whose last row was followed by a row gap.
fn end_section(y: f32) -> f32 {
    y - ROW_GAP + SECTION_GAP
}

fn workspaces_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    workspaces: &[WorkspaceModel],
) -> f32 {
    let title = canvas.t("WORKSPACES", "工作區");
    let mut y = section_header(canvas, col, y, title);
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    for ws in workspaces {
        let r = [col.x, y, col.w, WORKSPACE_H];
        if visible(r, col.clip).is_some() {
            let (fill, edge) = if ws.active {
                (c.secondary, c.ring.with_alpha(0.6))
            } else {
                (c.muted, c.border)
            };
            canvas.panel(r, fill, edge, radius);
            canvas.label(
                [r[0] + 10.0, r[1], r[2] - 20.0, r[3]],
                &ws.name,
                TextSpec::ui(UI_SIZE),
                c.foreground,
            );
        }
        y += WORKSPACE_H + ROW_GAP;
    }
    end_section(y)
}

fn layout_section(canvas: &mut Canvas<'_>, col: Column, y: f32) -> f32 {
    let title = canvas.t("LAYOUT", "版面");
    let y = section_header(canvas, col, y, title);
    let modes = [
        ("▥", "even-horizontal"),
        ("▤", "even-vertical"),
        ("▦", "tiled"),
    ];
    let button_w = ((col.w - 2.0 * ROW_GAP) / 3.0).max(0.0);
    for (i, (glyph, mode)) in modes.into_iter().enumerate() {
        let r = [
            col.x + i as f32 * (button_w + ROW_GAP),
            y,
            button_w,
            CONTROL_H,
        ];
        if fits(r, col.clip) {
            canvas.button(r, glyph, ButtonKind::Icon, UiAction::Layout(mode));
        }
    }
    end_section(y + CONTROL_H + ROW_GAP)
}

fn agents_section(canvas: &mut Canvas<'_>, col: Column, y: f32, agents: &[AgentModel]) -> f32 {
    let title = canvas.t("AGENTS", "代理");
    let mut y = section_header(canvas, col, y, title);
    if agents.is_empty() {
        let text = canvas.t("No agents reported yet", "尚無代理回報");
        let color = canvas.theme.colors.muted_foreground;
        canvas.label(
            [col.x, y, col.w, HEADER_H],
            text,
            TextSpec::ui(SMALL_SIZE),
            color,
        );
        y += HEADER_H + ROW_GAP;
    }
    for agent in agents {
        agent_row(canvas, col.clip, [col.x, y, col.w, AGENT_H], agent);
        y += AGENT_H + ROW_GAP;
    }
    end_section(y)
}

fn agent_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], agent: &AgentModel) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    let fill = if canvas.hovered(vis) {
        c.ghost_hover
    } else {
        c.muted
    };
    let edge = if agent.state == PaneState::Blocked {
        c.warning.with_alpha(0.6)
    } else {
        c.border
    };
    canvas.panel(r, fill, edge, radius);
    let word = state_name(agent.state);
    let chip_w = canvas.chip_width(word);
    let chip_x = r[0] + r[2] - 8.0 - chip_w;
    let chip_rect = [chip_x, r[1] + (r[3] - CHIP_H) / 2.0, chip_w, CHIP_H];
    canvas.chip(chip_rect, state_color(canvas.theme, agent.state), word);
    let title_w = (chip_x - CHIP_GAP - (r[0] + 10.0)).max(0.0);
    canvas.label(
        [r[0] + 10.0, r[1], title_w, r[3]],
        &agent.title,
        TextSpec::ui(UI_SIZE),
        c.foreground,
    );
    let action = UiAction::FocusAgent {
        tab_id: agent.tab_id,
        pane_id: agent.pane_id,
    };
    canvas.hit(vis, action);
}

/// Recent sessions: a header with the refresh button, then rows scrolled inside a clip.
fn recent_section(canvas: &mut Canvas<'_>, col: Column, y: f32, bottom: f32, model: &ChromeModel) {
    let title = canvas.t("RECENT SESSIONS", "最近工作階段");
    let color = canvas.theme.colors.muted_foreground;
    let label_rect = [col.x, y, (col.w - REFRESH_W).max(0.0), REFRESH_H];
    canvas.label(label_rect, title, TextSpec::ui(HEADER_SIZE).bold(), color);
    let refresh = [col.x + col.w - REFRESH_W, y, REFRESH_W, REFRESH_H];
    if fits(refresh, col.clip) {
        canvas.button(refresh, "↻", ButtonKind::Icon, UiAction::RefreshSessions);
    }
    let list_y = y + REFRESH_H + ROW_GAP;
    let list = [col.x, list_y, col.w, (bottom - list_y).max(0.0)];
    paint::push_clip(canvas.scene, list);
    let mut ry = list_y - model.recent_scroll.max(0.0);
    for item in &model.recent {
        recent_row(canvas, list, [col.x, ry, col.w, RECENT_H], item);
        ry += RECENT_H + ROW_GAP;
    }
    paint::pop_clip(canvas.scene);
}

fn recent_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], item: &RecentModel) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    let hover = !item.pending && canvas.hovered(vis);
    let fill = if hover { c.ghost_hover } else { c.muted };
    canvas.panel(r, fill, c.border, canvas.theme.radii.md);
    let (title_color, detail_color) = if item.pending {
        (c.muted_foreground, c.muted_foreground)
    } else {
        (c.foreground, c.muted_foreground)
    };
    let inner_w = (r[2] - 20.0).max(0.0);
    canvas.label(
        [r[0] + 10.0, r[1] + 5.0, inner_w, 17.0],
        &item.title,
        TextSpec::ui(SMALL_SIZE),
        title_color,
    );
    canvas.label(
        [r[0] + 10.0, r[1] + 22.0, inner_w, 14.0],
        &item.detail,
        TextSpec::ui(TINY_SIZE),
        detail_color,
    );
    if !item.pending {
        canvas.hit(vis, UiAction::Resume(item.id.clone()));
    }
}

#[cfg(test)]
#[path = "sidebar_tests.rs"]
mod tests;
