//! Left glass rail: the session tree (workspace ▸ tab ▸ pane), layouts and the recent
//! sessions grouped by project. Split out of `chrome.rs`; it shares that module's spacing
//! constants and clip helpers.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::chrome::{
    AGENT_H, CHIP_GAP, CHIP_H, CONTROL_H, HEADER_H, HEADER_SIZE, RECENT_H, REFRESH_H, REFRESH_W,
    ROW_GAP, SECTION_GAP, SIDEBAR_PAD, WORKSPACE_H, fits, visible,
};
use super::model::{
    ChromeModel, NodeKey, PaneNode, RecentGroup, RecentModel, TabNode, WorkspaceNode,
};
use super::paint::{self, Face, TextSpec};
use super::theme::state_color;
use super::tree;
use super::view::state_name;
use crate::desktop_protocol::PaneState;
use acme_theme::ThemeColor;

/// Indent per tree level: workspace 0, tab 1, pane 2.
const INDENT: f32 = 14.0;
/// Snap (magnetic) pane mode toggle in the layout row: two panes joined edge to edge.
const SNAP_GLYPH: &str = "◫";
/// Chevron slot at the left of a collapsible row, and the gap after it.
const CHEVRON_W: f32 = 16.0;
const CHEVRON_PAD: f32 = 4.0;
const TAB_ROW_H: f32 = 26.0;
const DOT: f32 = 6.0;
/// Pane close button, placed left of the state chip.
const CLOSE_W: f32 = 22.0;
const CLOSE_H: f32 = 20.0;
const CLOSE_GAP: f32 = 4.0;
/// Recent group header height (row pitch `GROUP_H + ROW_GAP`).
const GROUP_H: f32 = 28.0;
/// Space kept free below the tree: the layout block and one recent row with the refresh
/// header, so the lower sections always have room even when the tree is long.
const BELOW_TREE_H: f32 =
    (HEADER_H + ROW_GAP + CONTROL_H + SECTION_GAP) + (REFRESH_H + ROW_GAP + RECENT_H);

/// Scrollable areas the sidebar painted and the full height of their content, so the
/// shell routes the wheel by pointer position and clamps each offset exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SidebarMetrics {
    pub tree: [f32; 4],
    pub tree_content: f32,
    pub recent: [f32; 4],
    pub recent_content: f32,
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
    let bottom = rect[1] + rect[3] - SIDEBAR_PAD;
    let tree_bottom = (bottom - BELOW_TREE_H).max(rect[1] + SIDEBAR_PAD);
    let top = rect[1] + SIDEBAR_PAD;
    let (y, tree, tree_content) = tree_section(canvas, col, top, tree_bottom, model);
    let y = layout_section(canvas, col, y, model);
    let (recent, recent_content) = recent_section(canvas, col, y, bottom, model);
    paint::pop_clip(canvas.scene);
    SidebarMetrics {
        tree,
        tree_content,
        recent,
        recent_content,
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

/// Session tree under a SESSIONS header, scrolled by `model.tree_scroll` and clipped
/// above the space kept for lower sections. Returns the y where the layout section
/// starts, the tree area and the unclipped content height.
fn tree_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> (f32, [f32; 4], f32) {
    let tree = &model.tree;
    let title = canvas.t("SESSIONS", "工作階段");
    let top = section_header(canvas, col, y, title);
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
        y = workspace_node(canvas, tree_col, y, ws);
    }
    paint::pop_clip(canvas.scene);
    let content = y - start;
    (end_section(top + content).min(bottom), area, content)
}

/// One workspace row, then its tabs when it is expanded.
fn workspace_node(canvas: &mut Canvas<'_>, col: Column, y: f32, ws: &WorkspaceNode) -> f32 {
    let r = [col.x, y, col.w, WORKSPACE_H];
    if let Some(vis) = visible(r, col.clip) {
        workspace_row(canvas, vis, r, ws);
    }
    let mut y = y + WORKSPACE_H + ROW_GAP;
    if ws.expanded {
        for tab in &ws.tabs {
            y = tab_node(canvas, col, y, tab);
        }
    }
    y
}

fn workspace_row(canvas: &mut Canvas<'_>, vis: [f32; 4], r: [f32; 4], ws: &WorkspaceNode) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    let (fill, edge) = if ws.active {
        (c.secondary, c.ring.with_alpha(0.6))
    } else {
        (c.muted, c.border)
    };
    canvas.panel(r, fill, edge, radius);
    canvas.hit(
        vis,
        UiAction::ToggleNode(NodeKey::Workspace(ws.workspace_id)),
    );
    let slot = [r[0] + CHEVRON_PAD, r[1], CHEVRON_W, r[3]];
    chevron(canvas, slot, ws.expanded, c.muted_foreground);
    let count = ws.tabs.len().to_string();
    let count_spec = TextSpec::ui(SMALL_SIZE);
    let count_w = canvas.painter.measure(&count, count_spec).width;
    let count_x = r[0] + r[2] - 10.0 - count_w;
    canvas.label(
        [count_x, r[1], count_w, r[3]],
        &count,
        count_spec,
        c.muted_foreground,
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
    let word = state_name(pane.state);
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

fn layout_section(canvas: &mut Canvas<'_>, col: Column, y: f32, model: &ChromeModel) -> f32 {
    let title = canvas.t("LAYOUT", "版面");
    let y = section_header(canvas, col, y, title);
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
    end_section(y + CONTROL_H + ROW_GAP)
}

/// Recent sessions: a header with the refresh button, then grouped rows inside a clip.
fn recent_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> ([f32; 4], f32) {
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
    let start = list_y - model.recent_scroll.max(0.0);
    let mut ry = start;
    for group in &model.recent_groups {
        ry = recent_group(canvas, col, list, ry, group);
    }
    paint::pop_clip(canvas.scene);
    (list, ry - start)
}

/// A group header, then its items when expanded.
fn recent_group(
    canvas: &mut Canvas<'_>,
    col: Column,
    clip: [f32; 4],
    y: f32,
    group: &RecentGroup,
) -> f32 {
    group_header(canvas, clip, [col.x, y, col.w, GROUP_H], group);
    let mut y = y + GROUP_H + ROW_GAP;
    if group.expanded {
        for item in &group.items {
            let r = [col.x + INDENT, y, (col.w - INDENT).max(0.0), RECENT_H];
            recent_row(canvas, clip, r, item);
            y += RECENT_H + ROW_GAP;
        }
    }
    y
}

fn group_header(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], group: &RecentGroup) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    if canvas.hovered(vis) {
        canvas.fill(vis, c.ghost_hover, canvas.theme.radii.md);
    }
    canvas.hit(
        vis,
        UiAction::ToggleNode(NodeKey::RecentGroup(group.key.clone())),
    );
    let slot = [r[0] + CHEVRON_PAD, r[1], CHEVRON_W, r[3]];
    chevron(canvas, slot, group.expanded, c.muted_foreground);
    let count = group.items.len().to_string();
    let count_spec = TextSpec::ui(TINY_SIZE);
    let count_w = canvas.painter.measure(&count, count_spec).width;
    let count_x = r[0] + r[2] - 8.0 - count_w;
    canvas.label(
        [count_x, r[1], count_w, r[3]],
        &count,
        count_spec,
        c.muted_foreground,
    );
    let title_x = slot[0] + CHEVRON_W + CHEVRON_PAD;
    let title_w = (count_x - 6.0 - title_x).max(0.0);
    canvas.label(
        [title_x, r[1], title_w, r[3]],
        tree::group_label(&group.key, canvas.zh),
        TextSpec::ui(SMALL_SIZE).bold(),
        c.foreground,
    );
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
