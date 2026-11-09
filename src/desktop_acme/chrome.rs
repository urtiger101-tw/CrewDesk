//! Shell chrome: titlebar, status bar, empty pane state and modal dialogs. Each
//! element paints itself and registers its hit regions through [`Canvas`], so painting and
//! hit-testing share one set of rectangles. Geometry and labels follow `ui/components/*.slint`;
//! every label goes through `canvas.t` or [`pick`], so both languages share one code path.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction, hit_at};
use super::model::{AgentModel, ChromeModel, Dialog, RenameField, TabModel};
use super::paint::{self, TextSpec};
use super::prefs::FONT_DEFAULT;
use super::theme::{state_color, to_color};

const PAD: f32 = 10.0;
const SPACING: f32 = 8.0;
const TITLEBAR_H: f32 = 46.0;
const TITLEBAR_LEFT: f32 = 12.0;
const TITLEBAR_RIGHT: f32 = 10.0;
const STATUSBAR_H: f32 = 30.0;
const SIDEBAR_W: f32 = 280.0;
pub(super) const CONTROL_H: f32 = 28.0;
const LANG_W: f32 = 34.0;
const BRAND_SIZE: f32 = 14.0;
pub(super) const HEADER_SIZE: f32 = 11.0;
const TAB_H: f32 = 26.0;
const TAB_GAP: f32 = 4.0;
const TAB_TEXT_X: f32 = 30.0;
const TAB_PAD: f32 = 56.0;
const TAB_MAX_W: f32 = 240.0;
const TAB_MIN_W: f32 = 72.0;
pub(super) const CHIP_H: f32 = 20.0;
pub(super) const CHIP_GAP: f32 = 10.0;
pub(super) const SIDEBAR_PAD: f32 = 12.0;
pub(super) const ROW_GAP: f32 = 6.0;
pub(super) const SECTION_GAP: f32 = 14.0;
pub(super) const HEADER_H: f32 = 16.0;
pub(super) const WORKSPACE_H: f32 = 30.0;
pub(super) const AGENT_H: f32 = 34.0;
pub(super) const RECENT_H: f32 = 40.0;
pub(super) const REFRESH_W: f32 = 28.0;
pub(super) const REFRESH_H: f32 = 22.0;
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
const ATTENTION_PAD: f32 = 12.0;
const ATTENTION_FILL: f32 = 0.2;
const ATTENTION_HOVER_FILL: f32 = 0.3;
const ATTENTION_SPEC: TextSpec = TextSpec::ui(UI_SIZE).bold();
const TOOLTIP_H: f32 = 22.0;
const TOOLTIP_PAD: f32 = 8.0;
const TOOLTIP_GAP: f32 = 4.0;
const HINT_EN: &str = "Ctrl+Shift+A next agent · Alt+Shift+D split · Ctrl+= zoom";
const HINT_ZH: &str = "Ctrl+Shift+A 下一位代理 · Alt+Shift+D 分割 · Ctrl+= 放大";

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
pub(super) fn visible(rect: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    let x0 = rect[0].max(clip[0]);
    let y0 = rect[1].max(clip[1]);
    let x1 = (rect[0] + rect[2]).min(clip[0] + clip[2]);
    let y1 = (rect[1] + rect[3]).min(clip[1] + clip[3]);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// True when `rect` lies entirely inside `clip`.
pub(super) fn fits(rect: [f32; 4], clip: [f32; 4]) -> bool {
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
        ButtonKind::Ghost
    } else {
        ButtonKind::Accent
    };
    let af_text = format!("{}{autofocus}", pick(zh, "AutoFocus: ", "自動焦點："));
    let lang = if zh { "EN" } else { "中" };
    vec![
        ChromeButton::new(
            pick(zh, "+ Tab", "+ 分頁"),
            ButtonKind::Ghost,
            UiAction::NewTab,
        ),
        ChromeButton::new(
            pick(zh, "+ Pane", "+ 窗格"),
            ButtonKind::Ghost,
            UiAction::NewPane,
        ),
        ChromeButton::new(&af_text, af_kind, UiAction::ToggleAutofocus),
        ChromeButton::new(lang, ButtonKind::Ghost, UiAction::ToggleLanguage).with_width(LANG_W),
        ChromeButton::new("ⓘ", ButtonKind::Icon, UiAction::OpenAbout),
        // U+23FB has no glyph in the Windows symbol fonts; U+23CF (eject) does.
        ChromeButton::new("⏏", ButtonKind::Icon, UiAction::OpenQuit),
    ]
}

/// Header: sidebar toggle, brand, tabs, the "needs you" chip, then the right-aligned action
/// group. The tooltip for a hovered control is drawn last, outside the bar's clip.
pub fn titlebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.lg;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let hits_from = canvas.hits.len();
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
    let attention = (model.attention > 0).then(|| attention_text(canvas.zh, model.attention));
    let chip_slot = attention
        .as_deref()
        .map_or(0.0, |text| attention_chip_width(canvas, text) + SPACING);
    let tabs_w = (right_start - chip_slot - SPACING - x).max(0.0);
    tab_strip(
        canvas,
        [x, rect[1], tabs_w, rect[3]],
        &model.tabs,
        &model.agents,
    );
    if let Some(text) = attention.as_deref() {
        let w = attention_chip_width(canvas, text);
        attention_chip(canvas, [right_start - SPACING - w, y, w, CONTROL_H], text);
    }
    let mut bx = right_start;
    for (button, w) in actions.iter().zip(widths) {
        button.draw(canvas, [bx, y, w, CONTROL_H]);
        bx += w + SPACING;
    }
    paint::pop_clip(canvas.scene);
    titlebar_tooltip(canvas, rect, hits_from, model);
}

/// Label of the "needs you" chip, e.g. "● Needs you 2" or "● 需要你 2".
fn attention_text(zh: bool, count: usize) -> String {
    format!("● {} {count}", pick(zh, "Needs you", "需要你"))
}

fn attention_chip_width(canvas: &mut Canvas<'_>, text: &str) -> f32 {
    canvas.painter.measure(text, ATTENTION_SPEC).width + 2.0 * ATTENTION_PAD
}

/// Warning pill with the number of agents waiting for the user. A click jumps to the next.
fn attention_chip(canvas: &mut Canvas<'_>, rect: [f32; 4], text: &str) {
    let c = canvas.theme.colors;
    let fill = if canvas.hovered(rect) {
        ATTENTION_HOVER_FILL
    } else {
        ATTENTION_FILL
    };
    canvas.panel(rect, c.warning.with_alpha(fill), c.warning, rect[3] / 2.0);
    canvas.label_centered(rect, text, ATTENTION_SPEC, c.foreground);
    canvas.hit(rect, UiAction::NextAttention);
}

/// Name and shortcut shown on hover for a titlebar control; `None` when it has no tooltip.
fn tooltip_text(zh: bool, action: &UiAction) -> Option<String> {
    let (en, zh_name, keys) = match action {
        UiAction::ToggleSidebar => ("Toggle sidebar", "切換側邊欄", "Ctrl+Shift+B"),
        UiAction::NewTab => ("New tab", "新分頁", "Ctrl+Shift+T"),
        UiAction::NewPane => ("New pane", "新窗格", "Alt+Shift+D"),
        UiAction::ToggleAutofocus => ("AutoFocus", "自動焦點", ""),
        UiAction::ToggleLanguage => ("Switch language", "切換語言", "Ctrl+Shift+L"),
        UiAction::OpenAbout => ("About", "關於", ""),
        UiAction::OpenQuit => ("Quit all sessions", "結束全部工作階段", ""),
        UiAction::NextAttention => ("Next agent", "下一位代理", "Ctrl+Shift+A"),
        _ => return None,
    };
    let name = pick(zh, en, zh_name);
    Some(if keys.is_empty() {
        name.to_owned()
    } else {
        format!("{name}  {keys}")
    })
}

/// Tooltip below the titlebar control under the pointer. It is drawn after the bar's clip
/// so it is not cut off, registers no hit, and stays hidden while a dialog is open.
fn titlebar_tooltip(
    canvas: &mut Canvas<'_>,
    titlebar: [f32; 4],
    hits_from: usize,
    model: &ChromeModel,
) {
    let Some(pos) = canvas.pointer.pos else {
        return;
    };
    if model.dialog != Dialog::None {
        return;
    }
    let Some(hit) = hit_at(&canvas.hits[hits_from..], pos) else {
        return;
    };
    let (anchor, action) = (hit.rect, hit.action.clone());
    let Some(text) = tooltip_text(canvas.zh, &action) else {
        return;
    };
    let spec = TextSpec::ui(SMALL_SIZE);
    let w = canvas.painter.measure(&text, spec).width + 2.0 * TOOLTIP_PAD;
    let max_x = (titlebar[0] + titlebar[2] - w).max(titlebar[0]);
    let x = (anchor[0] + (anchor[2] - w) / 2.0).clamp(titlebar[0], max_x);
    let rect = [x, anchor[1] + anchor[3] + TOOLTIP_GAP, w, TOOLTIP_H];
    let c = canvas.theme.colors;
    canvas.panel(rect, c.surface_overlay, c.border, canvas.theme.radii.sm);
    canvas.label_centered(rect, &text, spec, c.foreground);
}

/// Capsule tabs from the left edge. Tabs shrink (titles elide) to share the strip; when
/// even the minimum width overflows, trailing tabs are dropped but the active tab stays.
fn tab_strip(canvas: &mut Canvas<'_>, area: [f32; 4], tabs: &[TabModel], agents: &[AgentModel]) {
    let y = area[1] + (area[3] - TAB_H) / 2.0;
    let widths = tab_widths(canvas, area[2], tabs);
    let mut x = area[0];
    for (tab, w) in tabs.iter().zip(widths) {
        if let Some(w) = w {
            let agent = agents
                .iter()
                .find(|a| a.tab_id == tab.tab_id && a.agent.is_some());
            draw_tab(canvas, [x, y, w, TAB_H], tab, agent);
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

fn draw_tab(canvas: &mut Canvas<'_>, r: [f32; 4], tab: &TabModel, agent: Option<&AgentModel>) {
    let c = canvas.theme.colors;
    let (fill, edge, fg) = if tab.active {
        (c.secondary, c.ring.with_alpha(0.45), c.foreground)
    } else if canvas.hovered(r) {
        (c.ghost_hover, c.border, c.foreground)
    } else {
        (c.muted, c.border, c.foreground)
    };
    canvas.panel(r, fill, edge, canvas.theme.radii.md);
    let state = tab.state.unwrap_or_default();
    let dot_color = state_color(canvas.theme, state);
    if r[2] >= TAB_PAD {
        let glyph = match agent.and_then(|a| a.agent.as_deref()) {
            Some("claude") => "C",
            Some("codex") => "X",
            Some("agy" | "antigravity") => "A",
            Some(_) => "@",
            None => ">",
        };
        canvas.label_centered(
            [r[0] + 7.0, r[1], 16.0, r[3]],
            glyph,
            TextSpec::ui(SMALL_SIZE).bold(),
            c.muted_foreground,
        );
        canvas.label_centered(
            [r[0] + r[2] - 22.0, r[1], 16.0, r[3]],
            super::theme::state_glyph(state),
            TextSpec {
                face: paint::Face::Symbol,
                ..TextSpec::ui(SMALL_SIZE)
            },
            dot_color,
        );
    }
    let label_rect = [r[0] + TAB_TEXT_X, r[1], (r[2] - TAB_PAD).max(0.0), r[3]];
    canvas.label(label_rect, &tab.title, TextSpec::ui(UI_SIZE), fg);
    canvas.hit(r, UiAction::SwitchTab(tab.tab_id));
}

/// Sidebar column: content x/width plus the rectangle that clips and bounds its hits.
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

/// Bottom strip: connection, AutoFocus, font and agent count on the left; the notice and the
/// keyboard hint on the right. The strip registers no hits.
pub fn statusbar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let mut x = status_chips(canvas, rect, model);
    // Notices keep priority. Otherwise show the visible-pane states while reserving
    // room for the existing shortcut hint; excess states remain in the sidebar.
    if model.notice.is_empty() {
        let hint = canvas
            .painter
            .measure(hint_text(canvas.zh), TextSpec::ui(TINY_SIZE + 1.0))
            .width;
        let limit = rect[0] + rect[2] - PAD - hint.min(rect[2] * 0.45) - CHIP_GAP;
        let count = ((limit - x) / 12.0).floor().max(0.0) as usize;
        for agent in model.agents.iter().take(count) {
            canvas.fill(
                [x + 3.0, rect[1] + (rect[3] - 6.0) / 2.0, 6.0, 6.0],
                state_color(canvas.theme, agent.state),
                3.0,
            );
            x += 12.0;
        }
    }
    status_text(canvas, rect, x, &model.notice);
    paint::pop_clip(canvas.scene);
}

/// The keyboard hint at the right edge, with the notice on its left. The notice keeps its
/// natural width first; the hint takes what is left and elides when the bar is narrow.
fn status_text(canvas: &mut Canvas<'_>, rect: [f32; 4], left: f32, notice: &str) {
    let right_end = rect[0] + rect[2] - PAD;
    let free = (right_end - left).max(0.0);
    let hint = hint_text(canvas.zh);
    let hint_spec = TextSpec::ui(TINY_SIZE + 1.0);
    let hint_natural = canvas.painter.measure(hint, hint_spec).width;
    let notice_reserve = if notice.is_empty() {
        0.0
    } else {
        canvas
            .painter
            .measure(notice, TextSpec::ui(SMALL_SIZE))
            .width
            + CHIP_GAP
    };
    let hint_w = hint_natural.min((free - notice_reserve).max(0.0));
    if hint_w > 0.0 {
        let muted = canvas.theme.colors.muted_foreground;
        canvas.label(
            [right_end - hint_w, rect[1], hint_w, rect[3]],
            hint,
            hint_spec,
            muted,
        );
    }
    let gap = if hint_w > 0.0 { CHIP_GAP } else { 0.0 };
    let notice_room = (free - hint_w - gap).max(0.0);
    if !notice.is_empty() && notice_room > 0.0 {
        draw_notice(canvas, [left, rect[1], notice_room, rect[3]], notice);
    }
}

/// Keyboard hint for the status bar, in the active language.
fn hint_text(zh: bool) -> &'static str {
    pick(zh, HINT_EN, HINT_ZH)
}

/// Chip with the terminal font size, shown only when it differs from the default.
/// Returns the x after the chip (unchanged when hidden).
fn font_chip(canvas: &mut Canvas<'_>, x: f32, chip_y: f32, size: f32) -> f32 {
    if (size - FONT_DEFAULT).abs() <= f32::EPSILON {
        return x;
    }
    let text = format!("{} {size}", canvas.t("Font", "字級"));
    let w = canvas.chip_width(&text);
    let info = canvas.theme.colors.info;
    canvas.chip([x, chip_y, w, CHIP_H], info, &text);
    x + w + CHIP_GAP
}

/// Connection chip, AutoFocus chip, font chip and agent count, left to right. Returns the x
/// after them.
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
    x = font_chip(canvas, x, chip_y, model.font_size);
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
        // r11: real dialog body by implementer B.
        Dialog::CloseTab { .. } => Vec::new(),
        Dialog::Quit => quit_parts(zh),
        Dialog::About => about_parts(zh),
        Dialog::Settings => vec![
            DialogPart::Line(pick(zh, "Settings", "設定").into(), Tone::Title),
            DialogPart::Buttons(vec![ChromeButton::new(
                pick(zh, "Switch to 中文", "Switch to English"),
                ButtonKind::Ghost,
                UiAction::ToggleLanguage,
            )]),
            DialogPart::Line(
                pick(zh, "Terminal font size", "終端字級").into(),
                Tone::Body,
            ),
            DialogPart::Buttons(vec![
                ChromeButton::new("−", ButtonKind::Ghost, UiAction::FontZoom(-1)),
                ChromeButton::new(
                    pick(zh, "Reset", "重設"),
                    ButtonKind::Ghost,
                    UiAction::FontZoom(0),
                ),
                ChromeButton::new("+", ButtonKind::Ghost, UiAction::FontZoom(1)),
            ]),
            DialogPart::Buttons(vec![ChromeButton::new(
                pick(zh, "Toggle snap ◫", "切換磁吸 ◫"),
                ButtonKind::Ghost,
                UiAction::ToggleSnap,
            )]),
            DialogPart::Buttons(vec![cancel_button(zh)]),
        ],
        Dialog::Machines => vec![
            DialogPart::Line(pick(zh, "Add machine", "新增機器").into(), Tone::Title),
            DialogPart::Line(
                pick(
                    zh,
                    "Use an existing SSH alias in a terminal:",
                    "在終端使用已設定的 SSH 別名：",
                )
                .into(),
                Tone::Body,
            ),
            DialogPart::Line("crewdesk-cli machine add HOST".into(), Tone::Muted),
            DialogPart::Line("crewdesk-cli machine list".into(), Tone::Muted),
            DialogPart::Line("crewdesk-cli federation".into(), Tone::Muted),
            DialogPart::Line(
                pick(
                    zh,
                    "Remote daemon and SSH must be set up first.",
                    "請先設定 SSH 並啟動遠端常駐程式。",
                )
                .into(),
                Tone::Body,
            ),
            DialogPart::Line(
                pick(
                    zh,
                    "This dialog does not connect or save machines.",
                    "此視窗不會連線或儲存機器。",
                )
                .into(),
                Tone::Muted,
            ),
            DialogPart::Buttons(vec![cancel_button(zh)]),
        ],
        Dialog::Rename(field) => rename_parts(zh, field),
        Dialog::ClosePane { pane_id, title } => close_pane_parts(zh, *pane_id, title),
    }
}

fn close_pane_parts(zh: bool, pane_id: u64, title: &str) -> Vec<DialogPart> {
    let heading = if zh {
        format!("關閉窗格「{title}」？")
    } else {
        format!("Close pane \"{title}\"?")
    };
    let body = pick(
        zh,
        "Its process is stopped. Other panes keep running.",
        "會停止此窗格的程式，其他窗格不受影響。",
    );
    let close = ChromeButton::new(
        pick(zh, "Close pane", "關閉窗格"),
        ButtonKind::Accent,
        UiAction::ConfirmClosePane(pane_id),
    );
    vec![
        DialogPart::Line(heading, Tone::Title),
        DialogPart::Line(body.into(), Tone::Body),
        DialogPart::Buttons(vec![cancel_button(zh), close]),
    ]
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
    let mut parts = vec![
        DialogPart::Line(title.into(), Tone::Title),
        DialogPart::Line(body.into(), Tone::Body),
        DialogPart::Line("Built with AcmeUI-Native".into(), Tone::Muted),
    ];
    parts.push(DialogPart::Line(
        pick(zh, "Keyboard shortcuts", "鍵盤快捷鍵").into(),
        Tone::Title,
    ));
    for (keys, en, zh_text) in super::shortcuts::HELP {
        let label = if zh { zh_text } else { en };
        parts.push(DialogPart::Line(format!("{keys}  {label}"), Tone::Body));
    }
    parts.push(DialogPart::Buttons(vec![close]));
    parts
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

/// Drop body lines from the end (keeping titles, fields and buttons) until the card fits
/// `available` height, so a long list such as the About shortcuts never pushes the
/// buttons off a small window.
fn fit_parts(mut parts: Vec<DialogPart>, available: f32) -> Vec<DialogPart> {
    while card_height(&parts) > available {
        let Some(index) = parts
            .iter()
            .rposition(|part| matches!(part, DialogPart::Line(_, Tone::Body)))
        else {
            break;
        };
        parts.remove(index);
    }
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
    let parts = fit_parts(parts, window[3] - 2.0 * DIALOG_MARGIN);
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
