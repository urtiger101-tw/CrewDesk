//! Workspace list, selected workspace tree, state-grouped agents and recent sessions.
//! Layout/settings/machine entries stay pinned below the independently scrolled lists.

mod agents;
mod rail;
mod recent;
mod tree;

use super::canvas::{ButtonKind, Canvas, TINY_SIZE, UI_SIZE, UiAction};
use super::chrome::{
    CONTROL_H, HEADER_H, HEADER_SIZE, RECENT_H, REFRESH_H, ROW_GAP, SECTION_GAP, SIDEBAR_PAD, fits,
};
use super::model::ChromeModel;
use super::paint::{self, Face, TextSpec};
use acme_theme::ThemeColor;
use agents::agent_section;
pub use rail::{rail, rail_tooltip};
use recent::recent_section;
use tree::{layout_section, tree_section};

/// Indent per tree level: workspace 0, tab 1, pane 2.
const INDENT: f32 = 14.0;
/// Snap (magnetic) pane mode toggle in the layout row: two panes joined edge to edge.
const SNAP_GLYPH: &str = "◫";
/// Chevron slot at the left of a collapsible row, and the gap after it.
const CHEVRON_W: f32 = 16.0;
const CHEVRON_PAD: f32 = 4.0;
const TAB_ROW_H: f32 = 26.0;
const DOT: f32 = 6.0;
/// Collapse `«` button at the right end of the WORKSPACES header row.
const COLLAPSE_W: f32 = 22.0;
/// Pane close button, placed left of the state chip.
const CLOSE_W: f32 = 22.0;
const CLOSE_H: f32 = 20.0;
const CLOSE_GAP: f32 = 4.0;
/// Recent group header height (row pitch `GROUP_H + ROW_GAP`).
const GROUP_H: f32 = 28.0;
const AGENT_ROW_H: f32 = 46.0;
/// Compact layouts followed by Settings and Add machine (side-by-side where readable).
const COMPACT_FOOTER_H: f32 = 2.0 * CONTROL_H + ROW_GAP;
const STACKED_FOOTER_H: f32 = 3.0 * CONTROL_H + 2.0 * ROW_GAP;

fn footer_height(w: f32) -> f32 {
    if w >= 180.0 {
        COMPACT_FOOTER_H
    } else {
        STACKED_FOOTER_H
    }
}

/// Scrollable areas the sidebar painted and the full height of their content, so the
/// shell routes the wheel by pointer position and clamps each offset exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SidebarMetrics {
    pub tree: [f32; 4],
    pub tree_content: f32,
    pub recent: [f32; 4],
    pub recent_content: f32,
    pub agents: [f32; 4],
    pub agent_content: f32,
}

impl SidebarMetrics {
    /// Largest scroll offset that still fills the tree area.
    pub fn tree_max(&self) -> f32 {
        (self.tree_content - self.tree[3]).max(0.0)
    }

    /// Largest scroll offset that still fills the recent list.
    pub fn recent_max(&self) -> f32 {
        (self.recent_content - self.recent[3]).max(0.0)
    }

    pub fn agent_max(&self) -> f32 {
        (self.agent_content - self.agents[3]).max(0.0)
    }
}

#[derive(Clone, Copy, Debug)]
struct Column {
    x: f32,
    w: f32,
    clip: [f32; 4],
}

/// Left glass rail: session tree, layouts and recent sessions.
pub fn sidebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) -> SidebarMetrics {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let col = Column {
        x: rect[0] + SIDEBAR_PAD,
        w: (rect[2] - 2.0 * SIDEBAR_PAD).max(0.0),
        clip: rect,
    };
    let top = rect[1] + SIDEBAR_PAD;
    let bottom = (rect[1] + rect[3] - SIDEBAR_PAD).max(top);
    let footer_h = footer_height(col.w);
    let footer_top = (bottom - footer_h).max(top);
    let content_bottom = (footer_top - SECTION_GAP).max(top);
    let content_col = Column {
        clip: [col.x, top, col.w, (content_bottom - top).max(0.0)],
        ..col
    };
    paint::push_clip(canvas.scene, content_col.clip);
    let tree_bottom = top + ((content_bottom - top) * 0.34).min(200.0);
    let (y, tree, tree_content) = tree_section(canvas, content_col, top, tree_bottom, model);
    let recent_reserve = if model.recent_collapsed {
        REFRESH_H
    } else {
        ((content_bottom - top) * 0.25).clamp(
            REFRESH_H,
            REFRESH_H + ROW_GAP + GROUP_H + ROW_GAP + RECENT_H,
        )
    };
    let agent_bottom = (content_bottom - recent_reserve - SECTION_GAP).max(y);
    let (y, agents, agent_content) = agent_section(canvas, content_col, y, agent_bottom, model);
    let (recent, recent_content) = recent_section(canvas, content_col, y, content_bottom, model);
    paint::pop_clip(canvas.scene);
    let y = layout_section(canvas, col, footer_top, model);
    let side_by_side = col.w >= 180.0;
    if side_by_side {
        let btn_w = ((col.w - ROW_GAP) / 2.0).max(0.0);
        let settings_rect = [col.x, y, btn_w, CONTROL_H];
        if fits(settings_rect, col.clip) {
            canvas.button(
                settings_rect,
                canvas.t("Settings", "設定"),
                ButtonKind::Ghost,
                UiAction::OpenSettings,
            );
        }
        let add_rect = [col.x + btn_w + ROW_GAP, y, btn_w, CONTROL_H];
        if fits(add_rect, col.clip) {
            canvas.button(
                add_rect,
                canvas.t("+ Add machine", "+ 新增機器"),
                ButtonKind::Ghost,
                UiAction::OpenMachines,
            );
        }
    } else {
        for (index, (text, action)) in [
            (canvas.t("Settings", "設定"), UiAction::OpenSettings),
            (
                canvas.t("+ Add machine", "+ 新增機器"),
                UiAction::OpenMachines,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let r = [
                col.x,
                y + index as f32 * (CONTROL_H + ROW_GAP),
                col.w,
                CONTROL_H,
            ];
            if fits(r, col.clip) {
                canvas.button(r, text, ButtonKind::Ghost, action);
            }
        }
    }
    if let Some(point) = canvas.pointer.pos
        && super::canvas::contains(agents, point)
        && canvas.hits.iter().rev().any(|hit| {
            super::canvas::contains(hit.rect, point)
                && matches!(hit.action, UiAction::FocusAgent { .. })
        })
        && content_bottom - top >= 44.0
    {
        let y = (point.1 + 18.0).min(content_bottom - 44.0).max(top);
        canvas.panel([col.x, y, col.w, 44.0], c.surface_overlay, c.border, radius);
        for (index, text) in [
            canvas.t(
                "Time since this GUI observed the state",
                "此視窗觀測到目前狀態後的經過時間",
            ),
            canvas.t(
                "Local observation, not task runtime",
                "僅本次視窗觀測，並非工作執行時間",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            canvas.label(
                [
                    col.x + 6.0,
                    y + 4.0 + index as f32 * 18.0,
                    (col.w - 12.0).max(0.0),
                    18.0,
                ],
                text,
                TextSpec::ui(TINY_SIZE + 1.0),
                c.foreground,
            );
        }
    }
    paint::pop_clip(canvas.scene);
    SidebarMetrics {
        tree,
        tree_content,
        recent,
        recent_content,
        agents,
        agent_content,
    }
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

/// Chevron glyph (▾ expanded, ▸ collapsed) centred in `slot`.
fn chevron(canvas: &mut Canvas<'_>, slot: [f32; 4], expanded: bool, color: ThemeColor) {
    let glyph = if expanded { "▾" } else { "▸" };
    let spec = TextSpec {
        face: Face::Symbol,
        ..TextSpec::ui(UI_SIZE)
    };
    canvas.label_centered(slot, glyph, spec, color);
}

#[cfg(test)]
mod tests;
