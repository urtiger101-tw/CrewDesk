//! Shell chrome: titlebar, sidebar, status bar, empty pane state and modal dialogs. Each
//! element paints itself and registers its hit regions through [`Canvas`], so painting and
//! hit-testing share one set of rectangles. Geometry and labels follow `ui/components/*.slint`;
//! every label goes through `canvas.t` or [`pick`], so both languages share one code path.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::model::{
    AgentModel, ChromeModel, Dialog, RecentModel, RenameField, TabModel, WorkspaceModel,
};
use super::paint::{self, TextSpec};
use super::theme::{state_color, to_color};
use super::view::state_name;
use crate::desktop_protocol::PaneState;

const PAD: f32 = 10.0;
const SPACING: f32 = 8.0;
const TITLEBAR_H: f32 = 46.0;
const TITLEBAR_LEFT: f32 = 12.0;
const TITLEBAR_RIGHT: f32 = 10.0;
const STATUSBAR_H: f32 = 30.0;
const SIDEBAR_W: f32 = 280.0;
const CONTROL_H: f32 = 28.0;
const LANG_W: f32 = 34.0;
const BRAND_SIZE: f32 = 15.0;
const HEADER_SIZE: f32 = 11.0;
const TAB_H: f32 = 28.0;
const TAB_GAP: f32 = 6.0;
const TAB_TEXT_X: f32 = 22.0;
const TAB_PAD: f32 = 30.0;
const TAB_MAX_W: f32 = 240.0;
const TAB_MIN_W: f32 = 72.0;
const TAB_DOT: f32 = 6.0;
const CHIP_H: f32 = 20.0;
const CHIP_GAP: f32 = 10.0;
const SIDEBAR_PAD: f32 = 12.0;
const ROW_GAP: f32 = 6.0;
const SECTION_GAP: f32 = 14.0;
const HEADER_H: f32 = 16.0;
const WORKSPACE_H: f32 = 30.0;
const AGENT_H: f32 = 34.0;
const RECENT_H: f32 = 40.0;
const REFRESH_W: f32 = 28.0;
const REFRESH_H: f32 = 22.0;
const DIALOG_MARGIN: f32 = 20.0;
const DIALOG_MAX_W: f32 = 420.0;
const DIALOG_PAD: f32 = 16.0;
const DIALOG_GAP: f32 = 12.0;
const TITLE_H: f32 = 22.0;
const LINE_H: f32 = 18.0;
const FIELD_H: f32 = 32.0;
const FIELD_INSET: f32 = 8.0;
const CARET_W: f32 = 1.0;
const BACKDROP_ALPHA: f32 = 0.7;

/// Window regions for the shell. Rects are `[x, y, w, h]` in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellLayout {
    pub titlebar: [f32; 4],
    pub sidebar: Option<[f32; 4]>,
    /// Where pane frames go; `PaneView::frame` is relative to its origin.
    pub panes: [f32; 4],
    pub statusbar: [f32; 4],
}

/// Window padding 10, spacing 8, titlebar 46, statusbar 30, sidebar 280 (only when open).
/// Sizes are clamped so a tiny window never yields a negative rectangle.
pub fn layout(width: f32, height: f32, sidebar_open: bool) -> ShellLayout {
    let inner_w = (width - 2.0 * PAD).max(0.0);
    let inner_h = (height - 2.0 * PAD).max(0.0);
    let titlebar_h = TITLEBAR_H.min(inner_h);
    let statusbar_h = STATUSBAR_H.min(inner_h - titlebar_h);
    let status_y = PAD + inner_h - statusbar_h;
    let body_top = (PAD + titlebar_h + SPACING).min(status_y);
    let body_bottom = (status_y - SPACING).max(body_top);
    let body_h = body_bottom - body_top;
    let (sidebar, pane_left) = if sidebar_open {
        let w = SIDEBAR_W.min(inner_w);
        (Some([PAD, body_top, w, body_h]), PAD + w + SPACING)
    } else {
        (None, PAD)
    };
    let panes_w = (PAD + inner_w - pane_left).max(0.0);
    ShellLayout {
        titlebar: [PAD, PAD, inner_w, titlebar_h],
        sidebar,
        panes: [pane_left, body_top, panes_w, body_h],
        statusbar: [PAD, status_y, inner_w, statusbar_h],
    }
}

/// Pick the label for the active language.
fn pick(zh: bool, en: &'static str, zh_text: &'static str) -> &'static str {
    if zh { zh_text } else { en }
}

/// The rectangle that `rect` covers inside `clip`, or `None` when nothing is visible.
fn visible(rect: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    let x0 = rect[0].max(clip[0]);
    let y0 = rect[1].max(clip[1]);
    let x1 = (rect[0] + rect[2]).min(clip[0] + clip[2]);
    let y1 = (rect[1] + rect[3]).min(clip[1] + clip[3]);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// True when `rect` lies entirely inside `clip`.
fn fits(rect: [f32; 4], clip: [f32; 4]) -> bool {
    rect[0] >= clip[0]
        && rect[1] >= clip[1]
        && rect[0] + rect[2] <= clip[0] + clip[2]
        && rect[1] + rect[3] <= clip[1] + clip[3]
}

/// One clickable chrome control: label, look, click action and an optional fixed width.
#[derive(Clone, Debug, PartialEq)]
struct ChromeButton {
    text: String,
    kind: ButtonKind,
    action: UiAction,
    fixed_w: Option<f32>,
}

impl ChromeButton {
    fn new(text: &str, kind: ButtonKind, action: UiAction) -> Self {
        Self {
            text: text.to_owned(),
            kind,
            action,
            fixed_w: None,
        }
    }

    fn with_width(mut self, width: f32) -> Self {
        self.fixed_w = Some(width);
        self
    }

    fn width(&self, canvas: &mut Canvas<'_>) -> f32 {
        match self.fixed_w {
            Some(w) => w,
            None => canvas.button_width(&self.text, self.kind),
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>, rect: [f32; 4]) {
        canvas.button(rect, &self.text, self.kind, self.action.clone());
    }
}

fn sidebar_toggle(open: bool) -> ChromeButton {
    let text = if open { "◧" } else { "☰" };
    ChromeButton::new(text, ButtonKind::Icon, UiAction::ToggleSidebar)
}

/// The right-hand action group of the titlebar, left to right.
fn titlebar_actions(zh: bool, autofocus: &str) -> Vec<ChromeButton> {
    let af_kind = if autofocus == "off" {
        ButtonKind::Metal
    } else {
        ButtonKind::Accent
    };
    let af_text = format!("{}{autofocus}", pick(zh, "AutoFocus: ", "自動焦點："));
    let lang = if zh { "EN" } else { "中" };
    vec![
        ChromeButton::new(
            pick(zh, "+ Tab", "+ 分頁"),
            ButtonKind::Metal,
            UiAction::NewTab,
        ),
        ChromeButton::new(
            pick(zh, "+ Pane", "+ 窗格"),
            ButtonKind::Metal,
            UiAction::NewPane,
        ),
        ChromeButton::new(&af_text, af_kind, UiAction::ToggleAutofocus),
        ChromeButton::new(lang, ButtonKind::Metal, UiAction::ToggleLanguage).with_width(LANG_W),
        ChromeButton::new("ⓘ", ButtonKind::Icon, UiAction::OpenAbout),
        // U+23FB has no glyph in the Windows symbol fonts; U+23CF (eject) does.
        ChromeButton::new("⏏", ButtonKind::Icon, UiAction::OpenQuit),
    ]
}

/// Header: sidebar toggle, brand, tabs, then the right-aligned action group.
pub fn titlebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.lg;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let y = rect[1] + (rect[3] - CONTROL_H) / 2.0;
    let mut x = rect[0] + TITLEBAR_LEFT;
    let toggle = sidebar_toggle(model.sidebar_open);
    let toggle_w = toggle.width(canvas);
    toggle.draw(canvas, [x, y, toggle_w, CONTROL_H]);
    x += toggle_w + SPACING;
    let brand = TextSpec::ui(BRAND_SIZE).bold();
    let brand_w = canvas.painter.measure("CrewDesk", brand).width;
    canvas.label(
        [x, rect[1], brand_w, rect[3]],
        "CrewDesk",
        brand,
        c.foreground,
    );
    x += brand_w + SPACING;
    let actions = titlebar_actions(canvas.zh, &model.autofocus);
    let widths: Vec<f32> = actions.iter().map(|b| b.width(canvas)).collect();
    let gaps = SPACING * actions.len().saturating_sub(1) as f32;
    let total: f32 = widths.iter().sum::<f32>() + gaps;
    let right_start = rect[0] + rect[2] - TITLEBAR_RIGHT - total;
    let tabs_w = (right_start - SPACING - x).max(0.0);
    tab_strip(canvas, [x, rect[1], tabs_w, rect[3]], &model.tabs);
    let mut bx = right_start;
    for (button, w) in actions.iter().zip(widths) {
        button.draw(canvas, [bx, y, w, CONTROL_H]);
        bx += w + SPACING;
    }
    paint::pop_clip(canvas.scene);
}

/// Capsule tabs from the left edge. Tabs shrink (titles elide) to share the strip; when
/// even the minimum width overflows, trailing tabs are dropped but the active tab stays.
fn tab_strip(canvas: &mut Canvas<'_>, area: [f32; 4], tabs: &[TabModel]) {
    let y = area[1] + (area[3] - TAB_H) / 2.0;
    let widths = tab_widths(canvas, area[2], tabs);
    let mut x = area[0];
    for (tab, w) in tabs.iter().zip(widths) {
        if let Some(w) = w {
            draw_tab(canvas, [x, y, w, TAB_H], tab);
            x += w + TAB_GAP;
        }
    }
}

/// Width per tab, `None` for a tab that is hidden because nothing smaller fits.
fn tab_widths(canvas: &mut Canvas<'_>, available: f32, tabs: &[TabModel]) -> Vec<Option<f32>> {
    let natural: Vec<f32> = tabs
        .iter()
        .map(|t| {
            let w = canvas
                .painter
                .measure(&t.title, TextSpec::ui(UI_SIZE))
                .width;
            (w + TAB_PAD).min(TAB_MAX_W)
        })
        .collect();
    let gaps = TAB_GAP * tabs.len().saturating_sub(1) as f32;
    if natural.iter().sum::<f32>() + gaps <= available {
        return natural.into_iter().map(Some).collect();
    }
    let fit = (available + TAB_GAP) / (TAB_MIN_W + TAB_GAP);
    let shown = (fit.floor() as usize).min(tabs.len());
    if shown == tabs.len() {
        let share = (available - gaps) / tabs.len() as f32;
        return natural.into_iter().map(|w| Some(w.min(share))).collect();
    }
    if shown == 0 {
        return tabs
            .iter()
            .map(|t| t.active.then_some(available.max(0.0)))
            .collect();
    }
    let active = tabs.iter().position(|t| t.active).unwrap_or(0);
    // The first tabs that fit, with the last slot given to the active tab if it is beyond.
    let keep = |i: usize| {
        if active < shown {
            i < shown
        } else {
            i + 1 < shown || i == active
        }
    };
    let share = (available - TAB_GAP * (shown - 1) as f32) / shown as f32;
    (0..tabs.len())
        .map(|i| keep(i).then_some(natural[i].min(share)))
        .collect()
}

fn draw_tab(canvas: &mut Canvas<'_>, r: [f32; 4], tab: &TabModel) {
    let c = canvas.theme.colors;
    let (fill, edge, fg) = if tab.active {
        (c.primary, c.ring, c.primary_foreground)
    } else if canvas.hovered(r) {
        (c.ghost_hover, c.border, c.foreground)
    } else {
        (c.muted, c.border, c.foreground)
    };
    canvas.panel(r, fill, edge, r[3] / 2.0);
    let state = tab.state.unwrap_or_default();
    let dot_color = state_color(canvas.theme, state);
    let dot_y = r[1] + (r[3] - TAB_DOT) / 2.0;
    canvas.fill(
        [r[0] + 10.0, dot_y, TAB_DOT, TAB_DOT],
        dot_color,
        TAB_DOT / 2.0,
    );
    let label_rect = [r[0] + TAB_TEXT_X, r[1], r[2] - TAB_PAD, r[3]];
    canvas.label(label_rect, &tab.title, TextSpec::ui(UI_SIZE), fg);
    canvas.hit(r, UiAction::SwitchTab(tab.tab_id));
}

/// Sidebar column: content x/width plus the rectangle that clips and bounds its hits.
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

/// Text shown in the pane area when no pane is visible.
pub fn empty_panes_message(zh: bool, connected: bool) -> &'static str {
    match (connected, zh) {
        (true, false) => "No panes in this tab",
        (true, true) => "此分頁沒有窗格",
        (false, false) => "Connecting to the CrewDesk daemon…",
        (false, true) => "正在連線 CrewDesk 常駐程式…",
    }
}

/// Centred message for a tab with no panes, or while the daemon is still connecting.
pub fn empty_panes(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let text = empty_panes_message(canvas.zh, model.connection == "connected");
    let color = canvas.theme.colors.muted_foreground;
    canvas.label_centered(rect, text, TextSpec::ui(UI_SIZE), color);
}

/// Bottom strip: connection, AutoFocus and agent count, a right-aligned notice and the
/// AcmeUI attribution. The strip registers no hits.
pub fn statusbar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let x = status_chips(canvas, rect, model);
    let built_spec = TextSpec::ui(TINY_SIZE + 1.0);
    let built_w = canvas
        .painter
        .measure("Built with AcmeUI", built_spec)
        .width;
    let built_x = rect[0] + rect[2] - PAD - built_w;
    let built_rect = [built_x, rect[1], built_w, rect[3]];
    canvas.label(
        built_rect,
        "Built with AcmeUI",
        built_spec,
        c.muted_foreground,
    );
    let notice_w = (built_x - CHIP_GAP - x).max(0.0);
    if !model.notice.is_empty() && notice_w > 0.0 {
        draw_notice(canvas, [x, rect[1], notice_w, rect[3]], &model.notice);
    }
    paint::pop_clip(canvas.scene);
}

/// Connection chip, AutoFocus chip and agent count, left to right. Returns the x after them.
fn status_chips(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) -> f32 {
    let c = canvas.theme.colors;
    let chip_y = rect[1] + (rect[3] - CHIP_H) / 2.0;
    let mut x = rect[0] + PAD;
    let conn_color = match model.connection {
        "connected" => c.success,
        "connecting" => c.info,
        _ => c.warning,
    };
    let conn_w = canvas.chip_width(model.connection);
    canvas.chip([x, chip_y, conn_w, CHIP_H], conn_color, model.connection);
    x += conn_w + CHIP_GAP;
    let af_text = format!("{}{}", canvas.t("AutoFocus ", "自動焦點 "), model.autofocus);
    let af_color = if model.autofocus == "off" {
        c.muted_foreground
    } else {
        c.info
    };
    let af_w = canvas.chip_width(&af_text);
    canvas.chip([x, chip_y, af_w, CHIP_H], af_color, &af_text);
    x += af_w + CHIP_GAP;
    let agents_text = format!("{}{}", canvas.t("Agents: ", "代理："), model.agents.len());
    let agents_spec = TextSpec::ui(SMALL_SIZE);
    let agents_w = canvas.painter.measure(&agents_text, agents_spec).width;
    let agents_rect = [x, rect[1], agents_w, rect[3]];
    canvas.label(agents_rect, &agents_text, agents_spec, c.muted_foreground);
    x + agents_w + CHIP_GAP
}

/// Warning text pushed to the right edge of `area`, elided on the left side of the space.
fn draw_notice(canvas: &mut Canvas<'_>, area: [f32; 4], text: &str) {
    let spec = TextSpec::ui(SMALL_SIZE);
    let natural = canvas.painter.measure(text, spec).width;
    let w = natural.min(area[2]);
    let x = area[0] + area[2] - w;
    let warning = canvas.theme.colors.warning;
    canvas.label([x, area[1], w, area[3]], text, spec, warning);
}

/// One line of dialog content. The tone picks its font and colour.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tone {
    Title,
    Body,
    Muted,
    Danger,
}

#[derive(Clone, Debug, PartialEq)]
enum DialogPart {
    Line(String, Tone),
    Field(RenameField),
    Buttons(Vec<ChromeButton>),
}

fn part_height(part: &DialogPart) -> f32 {
    match part {
        DialogPart::Line(_, Tone::Title) => TITLE_H,
        DialogPart::Line(..) => LINE_H,
        DialogPart::Field(_) => FIELD_H,
        DialogPart::Buttons(_) => CONTROL_H,
    }
}

/// The content of each dialog, in top-to-bottom order.
fn dialog_parts(zh: bool, dialog: &Dialog) -> Vec<DialogPart> {
    match dialog {
        Dialog::None => Vec::new(),
        Dialog::Quit => quit_parts(zh),
        Dialog::About => about_parts(zh),
        Dialog::Rename(field) => rename_parts(zh, field),
    }
}

fn cancel_button(zh: bool) -> ChromeButton {
    ChromeButton::new(
        pick(zh, "Cancel", "取消"),
        ButtonKind::Metal,
        UiAction::CloseDialog,
    )
}

fn quit_parts(zh: bool) -> Vec<DialogPart> {
    let title = pick(zh, "Quit all sessions?", "結束全部工作階段？");
    let body = pick(
        zh,
        "This stops the daemon and every pane.",
        "這會停止常駐程式和所有窗格。",
    );
    let quit_all = ChromeButton::new(
        pick(zh, "Quit all", "全部結束"),
        ButtonKind::Accent,
        UiAction::QuitAll,
    );
    vec![
        DialogPart::Line(title.into(), Tone::Title),
        DialogPart::Line(body.into(), Tone::Body),
        DialogPart::Buttons(vec![cancel_button(zh), quit_all]),
    ]
}

fn about_parts(zh: bool) -> Vec<DialogPart> {
    let title = pick(zh, "About CrewDesk", "關於 CrewDesk");
    let body = pick(
        zh,
        "Native desktop workspaces for coding agent teams.",
        "為程式代理團隊打造的原生桌面工作區。",
    );
    let close = ChromeButton::new(
        pick(zh, "Close", "關閉"),
        ButtonKind::Metal,
        UiAction::CloseDialog,
    );
    vec![
        DialogPart::Line(title.into(), Tone::Title),
        DialogPart::Line(body.into(), Tone::Body),
        DialogPart::Line("Built with AcmeUI-Native".into(), Tone::Muted),
        DialogPart::Buttons(vec![close]),
    ]
}

fn rename_parts(zh: bool, field: &RenameField) -> Vec<DialogPart> {
    let mut parts = vec![
        DialogPart::Line(pick(zh, "Rename tab", "重新命名分頁").into(), Tone::Title),
        DialogPart::Field(field.clone()),
    ];
    if !field.error.is_empty() {
        parts.push(DialogPart::Line(field.error.clone(), Tone::Danger));
    }
    let rename = ChromeButton::new(
        pick(zh, "Rename", "重新命名"),
        ButtonKind::Accent,
        UiAction::SubmitRename,
    );
    parts.push(DialogPart::Buttons(vec![cancel_button(zh), rename]));
    parts
}

fn card_height(parts: &[DialogPart]) -> f32 {
    let content: f32 = parts.iter().map(part_height).sum();
    let gaps = DIALOG_GAP * parts.len().saturating_sub(1) as f32;
    2.0 * DIALOG_PAD + content + gaps
}

/// Modal: a dim backdrop (click closes), a centred card (swallows clicks) and its content.
/// Returns the IME caret rect for the rename field, else `None`. Draws nothing for
/// `Dialog::None`.
pub fn dialog(canvas: &mut Canvas<'_>, window: [f32; 4], model: &ChromeModel) -> Option<[f32; 4]> {
    let parts = dialog_parts(canvas.zh, &model.dialog);
    if parts.is_empty() {
        return None;
    }
    let c = canvas.theme.colors;
    canvas.fill(window, c.background.with_alpha(BACKDROP_ALPHA), 0.0);
    canvas.hit(window, UiAction::CloseDialog);
    let card_w = (window[2] - 2.0 * DIALOG_MARGIN).clamp(0.0, DIALOG_MAX_W);
    let card_h = card_height(&parts);
    let card_x = window[0] + ((window[2] - card_w) / 2.0).max(0.0);
    let card_y = window[1] + ((window[3] - card_h) / 2.0).max(0.0);
    let card = [card_x, card_y, card_w, card_h];
    let radius = canvas.theme.radii.lg;
    canvas.panel(card, c.surface_overlay, c.border, radius);
    canvas.hit(card, UiAction::Swallow);
    draw_parts(canvas, card, &parts)
}

/// Stacks the dialog parts inside `card`; returns the caret rect if a field was drawn.
fn draw_parts(canvas: &mut Canvas<'_>, card: [f32; 4], parts: &[DialogPart]) -> Option<[f32; 4]> {
    let inner_x = card[0] + DIALOG_PAD;
    let inner_w = (card[2] - 2.0 * DIALOG_PAD).max(0.0);
    let mut y = card[1] + DIALOG_PAD;
    let mut caret = None;
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            y += DIALOG_GAP;
        }
        let rect = [inner_x, y, inner_w, part_height(part)];
        match part {
            DialogPart::Line(text, tone) => draw_line(canvas, rect, text, *tone),
            DialogPart::Field(field) => caret = Some(draw_field(canvas, rect, field)),
            DialogPart::Buttons(buttons) => draw_buttons(canvas, rect, buttons),
        }
        y += rect[3];
    }
    caret
}

fn draw_line(canvas: &mut Canvas<'_>, rect: [f32; 4], text: &str, tone: Tone) {
    let c = canvas.theme.colors;
    let (spec, color) = match tone {
        Tone::Title => (TextSpec::ui(BRAND_SIZE).bold(), c.foreground),
        Tone::Body => (TextSpec::ui(UI_SIZE), c.muted_foreground),
        Tone::Muted => (TextSpec::ui(SMALL_SIZE), c.muted_foreground),
        Tone::Danger => (TextSpec::ui(SMALL_SIZE), c.danger),
    };
    canvas.label(rect, text, spec, color);
}

/// Right-aligned button row, as in the Slint dialogs.
fn draw_buttons(canvas: &mut Canvas<'_>, row: [f32; 4], buttons: &[ChromeButton]) {
    let widths: Vec<f32> = buttons.iter().map(|b| b.width(canvas)).collect();
    let gaps = SPACING * buttons.len().saturating_sub(1) as f32;
    let total: f32 = widths.iter().sum::<f32>() + gaps;
    let mut x = row[0] + (row[2] - total).max(0.0);
    for (button, w) in buttons.iter().zip(widths) {
        button.draw(canvas, [x, row[1], w, row[3]]);
        x += w + SPACING;
    }
}

/// The rename field: input fill, ring edge, text with the IME preedit at the caret.
/// Returns the caret bar, which doubles as the IME caret rect.
fn draw_field(canvas: &mut Canvas<'_>, r: [f32; 4], field: &RenameField) -> [f32; 4] {
    let c = canvas.theme.colors;
    canvas.panel(r, c.input, c.ring, canvas.theme.radii.sm);
    let inner = [
        r[0] + FIELD_INSET,
        r[1],
        (r[2] - 2.0 * FIELD_INSET).max(0.0),
        r[3],
    ];
    let spec = TextSpec::ui(UI_SIZE);
    let chars = field.text.chars().count();
    let caret = field.caret.min(chars);
    let before: String = field.text.chars().take(caret).collect();
    let after: String = field.text.chars().skip(caret).collect();
    let before_w = canvas.painter.measure(&before, spec).width;
    let preedit_w = canvas.painter.measure(&field.preedit, spec).width;
    let caret_rel = before_w + preedit_w;
    // Scroll the text so the caret stays inside the field.
    let origin_x = inner[0] - (caret_rel - inner[2]).max(0.0);
    let line_h = canvas.painter.measure("Ag", spec).height;
    let text_y = r[1] + (r[3] - line_h) / 2.0;
    paint::push_clip(canvas.scene, inner);
    let mut x = origin_x;
    let ink = to_color(c.foreground);
    x += canvas
        .painter
        .text(canvas.scene, &before, spec, (x, text_y), ink);
    if !field.preedit.is_empty() {
        canvas
            .painter
            .text(canvas.scene, &field.preedit, spec, (x, text_y), ink);
        canvas.fill(
            [x, text_y + line_h - 1.0, preedit_w, 1.0],
            c.foreground,
            0.0,
        );
    }
    x += preedit_w;
    canvas
        .painter
        .text(canvas.scene, &after, spec, (x, text_y), ink);
    paint::pop_clip(canvas.scene);
    let caret_x = origin_x + caret_rel;
    let bar = [caret_x, r[1] + 6.0, CARET_W, r[3] - 12.0];
    canvas.fill(bar, c.foreground, 0.0);
    bar
}

#[cfg(test)]
#[path = "chrome_tests.rs"]
mod tests;
