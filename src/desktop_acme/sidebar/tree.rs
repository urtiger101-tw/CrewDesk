//! Session tree under the SESSIONS header and the layout section below it.

use super::super::canvas::{ButtonKind, Canvas, SMALL_SIZE, UI_SIZE, UiAction};
use super::super::chrome::{
    AGENT_H, CHIP_GAP, CHIP_H, CONTROL_H, HEADER_H, ROW_GAP, WORKSPACE_H, fits, visible,
};
use super::super::model::{ChromeModel, NodeKey, PaneNode, SidebarMode, TabNode, WorkspaceNode};
use super::super::paint::{self, Face, TextSpec};
use super::super::theme::state_color;
use super::super::view::state_name;
use super::{
    CHEVRON_PAD, CHEVRON_W, CLOSE_GAP, CLOSE_H, CLOSE_W, COLLAPSE_W, Column, DOT, INDENT,
    SNAP_GLYPH, TAB_ROW_H, chevron, end_section, section_header,
};
use crate::desktop_protocol::PaneState;

/// Session tree under a SESSIONS header, scrolled by `model.tree_scroll` and clipped
/// above the space kept for lower sections. Returns the y where the layout section
/// starts, the tree area and the unclipped content height.
pub(super) fn tree_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> (f32, [f32; 4], f32) {
    let tree = &model.tree;
    let title = canvas.t("WORKSPACES", "工作區");
    let top = section_header(canvas, col, y, title);
    // `«` sits at the right end of the header row and collapses the sidebar to the rail.
    let collapse = [col.x + col.w - COLLAPSE_W, y, COLLAPSE_W, top - y];
    if fits(collapse, col.clip) {
        canvas.button(
            collapse,
            "«",
            ButtonKind::Icon,
            UiAction::SetSidebar(SidebarMode::Rail),
        );
    }
    let area = [col.x, top, col.w, (bottom - top).max(0.0)];
    let mut y = top - model.tree_scroll.max(0.0);
    let start = y;
    let tree_col = Column { clip: area, ..col };
    paint::push_clip(canvas.scene, area);
    if tree.is_empty() {
        let text = canvas.t("No sessions yet", "尚無工作階段");
        let color = canvas.theme.colors.muted_foreground;
        canvas.label(
            [col.x, y, col.w, HEADER_H],
            text,
            TextSpec::ui(SMALL_SIZE),
            color,
        );
        y += HEADER_H + ROW_GAP;
    }
    for ws in tree {
        let r = [col.x, y, col.w, WORKSPACE_H];
        if let Some(vis) = visible(r, area) {
            workspace_row(canvas, vis, r, ws);
        }
        y += WORKSPACE_H + ROW_GAP;
    }
    if let Some(ws) = tree.iter().find(|ws| ws.active && ws.expanded) {
        for tab in &ws.tabs {
            y = tab_node(canvas, tree_col, y, tab);
        }
    }
    paint::pop_clip(canvas.scene);
    let content = y - start;
    (end_section(top + content).min(bottom), area, content)
}

fn workspace_row(canvas: &mut Canvas<'_>, vis: [f32; 4], r: [f32; 4], ws: &WorkspaceNode) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    if ws.active || canvas.hovered(vis) {
        canvas.fill(
            r,
            if ws.active {
                c.secondary
            } else {
                c.ghost_hover
            },
            radius,
        );
    }
    canvas.hit(vis, UiAction::SelectWorkspace(ws.workspace_id));
    let slot = [r[0] + CHEVRON_PAD, r[1], CHEVRON_W, r[3]];
    canvas.label_centered(
        slot,
        "▣",
        TextSpec {
            face: Face::Symbol,
            ..TextSpec::ui(UI_SIZE)
        },
        c.muted_foreground,
    );
    if ws.active {
        let toggle = [r[0] + r[2] - CHEVRON_W - CHEVRON_PAD, r[1], CHEVRON_W, r[3]];
        chevron(canvas, toggle, ws.expanded, c.muted_foreground);
        if let Some(chev_vis) = visible(toggle, vis) {
            canvas.hit(
                chev_vis,
                UiAction::ToggleNode(NodeKey::Workspace(ws.workspace_id)),
            );
        }
    }
    let attention = ws
        .tabs
        .iter()
        .map(|tab| {
            if tab.panes.is_empty() {
                usize::from(tab.state == Some(PaneState::Blocked))
            } else {
                tab.panes
                    .iter()
                    .filter(|pane| pane.state == PaneState::Blocked)
                    .count()
            }
        })
        .sum::<usize>();
    let count = if attention > 0 {
        format!("! {attention}")
    } else {
        String::new()
    };
    let count_spec = TextSpec::ui(SMALL_SIZE);
    let count_w = canvas.painter.measure(&count, count_spec).width;
    let count_x = r[0] + r[2] - CHEVRON_W - 10.0 - count_w;
    canvas.label(
        [count_x, r[1], count_w, r[3]],
        &count,
        count_spec,
        c.warning,
    );
    let name_x = slot[0] + CHEVRON_W + CHEVRON_PAD;
    let name_w = (count_x - CHIP_GAP / 2.0 - name_x).max(0.0);
    canvas.label(
        [name_x, r[1], name_w, r[3]],
        &ws.name,
        TextSpec::ui(UI_SIZE),
        c.foreground,
    );
}

/// One tab row, then its panes when the tab is expanded and has panes.
fn tab_node(canvas: &mut Canvas<'_>, col: Column, y: f32, tab: &TabNode) -> f32 {
    let r = [col.x + INDENT, y, (col.w - INDENT).max(0.0), TAB_ROW_H];
    tab_row(canvas, col.clip, r, tab);
    let mut y = y + TAB_ROW_H + ROW_GAP;
    if tab.expanded {
        for pane in &tab.panes {
            pane_row(
                canvas,
                col.clip,
                [
                    col.x + 2.0 * INDENT,
                    y,
                    (col.w - 2.0 * INDENT).max(0.0),
                    AGENT_H,
                ],
                pane,
            );
            y += AGENT_H + ROW_GAP;
        }
    }
    y
}

fn tab_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], tab: &TabNode) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    if tab.active {
        canvas.panel(r, c.secondary, c.border, radius);
    } else if canvas.hovered(vis) {
        canvas.fill(vis, c.ghost_hover, radius);
    }
    canvas.hit(vis, UiAction::SwitchTab(tab.tab_id));
    let slot = [r[0] + CHEVRON_PAD, r[1], CHEVRON_W, r[3]];
    if !tab.panes.is_empty() {
        chevron(canvas, slot, tab.expanded, c.muted_foreground);
        if let Some(chev_vis) = visible(slot, clip) {
            canvas.hit(chev_vis, UiAction::ToggleNode(NodeKey::Tab(tab.tab_id)));
        }
    }
    let mut text_x = slot[0] + CHEVRON_W + CHEVRON_PAD;
    if let Some(state) = tab.state {
        let dot = [text_x, r[1] + (r[3] - DOT) / 2.0, DOT, DOT];
        canvas.fill(dot, state_color(canvas.theme, state), DOT / 2.0);
        text_x += DOT + CHEVRON_PAD;
    }
    let title_w = (r[0] + r[2] - 6.0 - text_x).max(0.0);
    canvas.label(
        [text_x, r[1], title_w, r[3]],
        &tab.title,
        TextSpec::ui(SMALL_SIZE),
        c.foreground,
    );
}

/// One pane row: title, close button, state chip. The close button is registered after
/// the row hit so it sits on top of it.
fn pane_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], pane: &PaneNode) {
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
    let edge = if pane.focused {
        c.ring.with_alpha(0.6)
    } else if pane.state == PaneState::Blocked {
        c.warning.with_alpha(0.6)
    } else {
        c.border
    };
    canvas.panel(r, fill, edge, radius);
    let action = UiAction::FocusAgent {
        tab_id: pane.tab_id,
        pane_id: pane.pane_id,
    };
    canvas.hit(vis, action);
    let word = if canvas.zh {
        match pane.state {
            PaneState::Working => "進行中",
            PaneState::Blocked => "需要你",
            PaneState::Done => "完成",
            PaneState::Idle => "閒置",
            PaneState::Unknown => "未知",
        }
    } else {
        state_name(pane.state)
    };
    let chip_w = canvas.chip_width(word);
    let chip_x = r[0] + r[2] - 8.0 - chip_w;
    let chip_rect = [chip_x, r[1] + (r[3] - CHIP_H) / 2.0, chip_w, CHIP_H];
    canvas.chip(chip_rect, state_color(canvas.theme, pane.state), word);
    let close_x = chip_x - CLOSE_GAP - CLOSE_W;
    let close = [close_x, r[1] + (r[3] - CLOSE_H) / 2.0, CLOSE_W, CLOSE_H];
    if fits(close, clip) {
        canvas.button(
            close,
            "×",
            ButtonKind::Icon,
            UiAction::ClosePane(pane.pane_id),
        );
    }
    let text_x = r[0] + 10.0;
    let title_w = (close_x - CHIP_GAP / 2.0 - text_x).max(0.0);
    canvas.label(
        [text_x, r[1], title_w, r[3]],
        &pane.title,
        TextSpec::ui(UI_SIZE),
        c.foreground,
    );
}

pub(super) fn layout_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    model: &ChromeModel,
) -> f32 {
    let modes = [
        ("▥", "even-horizontal"),
        ("▤", "even-vertical"),
        ("▦", "tiled"),
    ];
    let button_w = ((col.w - 3.0 * ROW_GAP) / 4.0).max(0.0);
    let slot = |i: usize| {
        [
            col.x + i as f32 * (button_w + ROW_GAP),
            y,
            button_w,
            CONTROL_H,
        ]
    };
    for (i, (glyph, mode)) in modes.into_iter().enumerate() {
        let r = slot(i);
        if fits(r, col.clip) {
            canvas.button(r, glyph, ButtonKind::Icon, UiAction::Layout(mode));
        }
    }
    // Snap toggle: accent while on, so the state is visible at a glance.
    let r = slot(modes.len());
    if fits(r, col.clip) {
        let kind = if model.snap {
            ButtonKind::IconOn
        } else {
            ButtonKind::Icon
        };
        canvas.button(r, SNAP_GLYPH, kind, UiAction::ToggleSnap);
    }
    y + CONTROL_H + ROW_GAP
}
