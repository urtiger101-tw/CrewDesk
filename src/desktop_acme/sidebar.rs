//! Workspace list, selected workspace tree, state-grouped agents and recent sessions.
//! Layout/settings/machine entries stay pinned below the independently scrolled lists.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::chrome::{
    AGENT_H, CHIP_GAP, CHIP_H, CONTROL_H, HEADER_H, HEADER_SIZE, RECENT_H, REFRESH_H, REFRESH_W,
    ROW_GAP, SECTION_GAP, SIDEBAR_PAD, WORKSPACE_H, fits, visible,
};
use super::model::{
    AgentModel, ChromeModel, NodeKey, PaneNode, RecentGroup, RecentModel, TabNode, WorkspaceNode,
};
use super::paint::{self, Face, TextSpec};
use super::theme::{agent_color, state_color};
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
    let title = canvas.t("WORKSPACES", "工作區");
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

/// Done / Working (including Blocked) / Idle (including Unknown), with an independent
/// clip so a long agent list cannot displace Recent or the bottom controls.
fn agent_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> (f32, [f32; 4], f32) {
    if bottom - y < HEADER_H + ROW_GAP {
        return (bottom, [col.x, bottom, col.w, 0.0], 0.0);
    }
    let title = canvas.t(
        "AGENTS · visible · observed here",
        "代理 · 目前窗格 · 本次觀測",
    );
    let top = section_header(canvas, col, y, title);
    let area = [col.x, top, col.w, (bottom - top).max(0.0)];
    let mut y = top - model.agent_scroll.max(0.0);
    let start = y;
    paint::push_clip(canvas.scene, area);
    for state in [PaneState::Done, PaneState::Working, PaneState::Idle] {
        let agents: Vec<&AgentModel> = model
            .agents
            .iter()
            .filter(|a| match state {
                PaneState::Working => matches!(a.state, PaneState::Working | PaneState::Blocked),
                PaneState::Idle => matches!(a.state, PaneState::Idle | PaneState::Unknown),
                _ => a.state == state,
            })
            .collect();
        let group = match state {
            PaneState::Done => canvas.t("Done", "完成"),
            PaneState::Working => canvas.t("Working", "進行中"),
            _ => canvas.t("Idle", "閒置"),
        };
        let header = [col.x, y, col.w, HEADER_H];
        if visible(header, area).is_some() {
            canvas.label(
                header,
                &format!("{group}  {}", agents.len()),
                TextSpec::ui(HEADER_SIZE).bold(),
                canvas.theme.colors.muted_foreground,
            );
        }
        y += HEADER_H + ROW_GAP;
        for agent in agents {
            agent_row(canvas, area, [col.x, y, col.w, AGENT_ROW_H], agent);
            y += AGENT_ROW_H + ROW_GAP;
        }
    }
    paint::pop_clip(canvas.scene);
    let content = y - start;
    (end_section(top + content).min(bottom), area, content)
}

fn agent_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], agent: &AgentModel) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    if canvas.hovered(vis) {
        canvas.fill(r, c.ghost_hover, canvas.theme.radii.sm);
    }
    canvas.hit(
        vis,
        UiAction::FocusAgent {
            tab_id: agent.tab_id,
            pane_id: agent.pane_id,
        },
    );
    let glyph = agent
        .agent
        .as_deref()
        .and_then(|name| name.chars().next())
        .map_or_else(|| "◆".into(), |letter| letter.to_uppercase().to_string());
    let identity = agent_color(canvas.theme, agent.agent.as_deref());
    canvas.fill(
        [r[0], r[1] + 3.0, 20.0, 20.0],
        identity.with_alpha(0.12),
        canvas.theme.radii.sm,
    );
    canvas.label_centered(
        [r[0], r[1] + 3.0, 20.0, 20.0],
        &glyph,
        TextSpec {
            face: Face::Symbol,
            ..TextSpec::ui(UI_SIZE)
        },
        identity,
    );
    let name = agent
        .agent
        .as_deref()
        .unwrap_or(canvas.t("Terminal", "終端機"));
    let title = if agent.project.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {}", agent.project)
    };
    let state = state_text(canvas.zh, agent);
    let state = state.as_str();
    let state_w = canvas
        .painter
        .measure(state, TextSpec::ui(TINY_SIZE + 1.0))
        .width;
    let right = r[0] + r[2] - 4.0;
    canvas.label(
        [right - state_w, r[1] + 3.0, state_w, 18.0],
        state,
        TextSpec::ui(TINY_SIZE + 1.0),
        state_color(canvas.theme, agent.state),
    );
    canvas.label(
        [
            r[0] + 24.0,
            r[1] + 3.0,
            (r[2] - 32.0 - state_w).max(0.0),
            18.0,
        ],
        &title,
        TextSpec::ui(SMALL_SIZE),
        identity,
    );
    let secs = agent.observed_secs;
    let elapsed = if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    };
    let time_w = canvas
        .painter
        .measure(&elapsed, TextSpec::ui(TINY_SIZE + 1.0))
        .width;
    canvas.label(
        [right - time_w, r[1] + 24.0, time_w, 16.0],
        &elapsed,
        TextSpec::ui(TINY_SIZE + 1.0),
        c.muted_foreground,
    );
    canvas.label(
        [
            r[0] + 24.0,
            r[1] + 24.0,
            (r[2] - 32.0 - time_w).max(0.0),
            16.0,
        ],
        &agent.title,
        TextSpec::ui(SMALL_SIZE),
        c.muted_foreground,
    );
}

/// Recent sessions: a header with the refresh button, then grouped rows inside a clip.
fn recent_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> ([f32; 4], f32) {
    let title = canvas.t("RECENT", "最近工作階段");
    let color = canvas.theme.colors.muted_foreground;
    let label_rect = [col.x, y, (col.w - REFRESH_W).max(0.0), REFRESH_H];
    let slot = [col.x + CHEVRON_PAD, y, CHEVRON_W, REFRESH_H];
    chevron(canvas, slot, !model.recent_collapsed, color);
    canvas.label(
        [
            label_rect[0] + 24.0,
            label_rect[1],
            (label_rect[2] - 24.0).max(0.0),
            label_rect[3],
        ],
        title,
        TextSpec::ui(HEADER_SIZE).bold(),
        color,
    );
    if fits(label_rect, col.clip) {
        canvas.hit(label_rect, UiAction::ToggleRecent);
    }
    let refresh = [col.x + col.w - REFRESH_W, y, REFRESH_W, REFRESH_H];
    if fits(refresh, col.clip) {
        canvas.button(refresh, "↻", ButtonKind::Icon, UiAction::RefreshSessions);
    }
    if model.recent_collapsed {
        return ([col.x, y + REFRESH_H, col.w, 0.0], 0.0);
    }
    let list_y = y + REFRESH_H + ROW_GAP;
    let list = [col.x, list_y, col.w, (bottom - list_y).max(0.0)];
    paint::push_clip(canvas.scene, list);
    let start = list_y - model.recent_scroll.max(0.0);
    let mut ry = start;
    if model.recent_groups.is_empty() {
        let text = canvas.t("No recent sessions", "尚無最近工作階段");
        let hint = canvas.t(
            "Past sessions appear here to resume",
            "過去的工作階段會顯示在此以供恢復",
        );
        let color = canvas.theme.colors.muted_foreground;
        let r1 = [col.x, ry, col.w, HEADER_H];
        if visible(r1, list).is_some() {
            canvas.label(r1, text, TextSpec::ui(SMALL_SIZE), color);
        }
        ry += HEADER_H + 2.0;
        let r2 = [col.x, ry, col.w, HEADER_H];
        if visible(r2, list).is_some() {
            canvas.label(r2, hint, TextSpec::ui(TINY_SIZE), color);
        }
        ry += HEADER_H + ROW_GAP;
    } else {
        for group in &model.recent_groups {
            ry = recent_group(canvas, col, list, ry, group);
        }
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
        if group.items.is_empty() {
            let text = if matches!(group.key.as_str(), "agy" | "sigma") {
                canvas.t("History source not connected", "歷史來源尚未接入")
            } else {
                canvas.t("No sessions", "尚無工作階段")
            };
            let r = [col.x + INDENT, y, (col.w - INDENT).max(0.0), HEADER_H];
            if visible(r, clip).is_some() {
                canvas.label(
                    r,
                    text,
                    TextSpec::ui(TINY_SIZE),
                    canvas.theme.colors.muted_foreground,
                );
            }
            y += HEADER_H + ROW_GAP;
        }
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
    let count = if group.items.is_empty() && matches!(group.key.as_str(), "agy" | "sigma") {
        "—".into()
    } else {
        group.items.len().to_string()
    };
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
        let action = match item.tab_id {
            Some(tab_id) => UiAction::SwitchTab(tab_id),
            None => UiAction::Resume(item.id.clone()),
        };
        canvas.hit(vis, action);
    }
}

#[cfg(test)]
#[path = "sidebar_tests.rs"]
mod tests;

/// Row status text; a Working parent with running subagents reports their count.
pub(super) fn state_text(zh: bool, agent: &AgentModel) -> String {
    let pick = |en: &'static str, zh_text: &'static str| if zh { zh_text } else { en };
    match agent.state {
        PaneState::Working if agent.subagents_running > 0 => {
            let n = agent.subagents_running;
            if zh {
                format!("● 工作中 · {n} 子代理")
            } else {
                format!("● Working · {n} sub")
            }
        }
        PaneState::Done => pick("✓ Done", "✓ 完成").to_owned(),
        PaneState::Working => pick("● Working", "● 進行中").to_owned(),
        PaneState::Blocked => pick("! Blocked", "! 需要你").to_owned(),
        PaneState::Idle => pick("○ Idle", "○ 閒置").to_owned(),
        PaneState::Unknown => pick("? Unknown", "? 未知").to_owned(),
    }
}
