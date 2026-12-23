//! Shell chrome: titlebar, status bar and empty pane state. Each element paints itself and
//! registers its hit regions through [`Canvas`], so painting and hit-testing share one set of
//! rectangles. Popup menus, caption buttons and modal dialogs live in `menu`, `caption` and
//! `dialogs`. Geometry and labels follow `ui/components/*.slint`; every label goes through
//! `canvas.t` or [`pick`], so both languages share one code path.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction, hit_at};
use super::caption::CAPTION_W;
pub(super) use super::caption::{caption_buttons, window_frame};
pub(super) use super::dialogs::dialog;
pub(super) use super::menu::{MenuItem, menu, menu_items};
use super::model::{ChromeModel, Dialog, SidebarMode, TabModel};
use super::paint::{self, Face, TextSpec};
use super::prefs::FONT_DEFAULT;
use super::theme::state_color;
use acme_theme::{ColorTokens, ThemeColor};

const PAD: f32 = 10.0;
pub(super) const SPACING: f32 = 8.0;
/// Height of the titlebar; the body, dialogs and menus start below it.
pub(super) const TITLEBAR_H: f32 = 32.0;
const TOGGLE_X: f32 = 4.0;
const RIGHT_PAD: f32 = 4.0;
const STATUSBAR_H: f32 = 30.0;
const SIDEBAR_W: f32 = 280.0;
/// Width of the collapsed icon rail (panel edge to edge); content keeps `SIDEBAR_PAD`.
pub(super) const RAIL_W: f32 = 52.0;
pub(super) const CONTROL_H: f32 = 28.0;
pub(super) const BRAND_SIZE: f32 = 14.0;
const BRAND_MIN_W: f32 = 900.0;
const BRAND_SPEC: TextSpec = TextSpec::ui(BRAND_SIZE).bold();
pub(super) const HEADER_SIZE: f32 = 11.0;
const TAB_H: f32 = 28.0;
const TAB_TOP: f32 = 4.0;
const TAB_GAP: f32 = 2.0;
const TAB_TEXT_X: f32 = 30.0;
const TAB_PAD: f32 = 74.0;
const TAB_MAX_W: f32 = 220.0;
const TAB_MIN_W: f32 = 88.0;
const TAB_RADIUS: f32 = 8.0;
const CLOSE_BTN: f32 = 20.0;
const HOST_STRIP_H: f32 = 2.0;
const HOST_NAME_MIN_W: f32 = 160.0;
const NEWTAB_W: f32 = 28.0;
const DROPDOWN_W: f32 = 20.0;
const OVERFLOW_W: f32 = 32.0;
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
const ATTENTION_PAD: f32 = 12.0;
const ATTENTION_FILL: f32 = 0.2;
const ATTENTION_HOVER_FILL: f32 = 0.3;
const ATTENTION_SPEC: TextSpec = TextSpec::ui(UI_SIZE).bold();
pub(super) const TOOLTIP_H: f32 = 22.0;
pub(super) const TOOLTIP_PAD: f32 = 8.0;
pub(super) const TOOLTIP_GAP: f32 = 4.0;
const HINT_EN: &str = "Ctrl+Shift+A next agent · Alt+Shift+D split · Ctrl+= zoom";
const HINT_ZH: &str = "Ctrl+Shift+A 下一位代理 · Alt+Shift+D 分割 · Ctrl+= 放大";

/// Window regions for the shell. Rects are `[x, y, w, h]` in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellLayout {
    pub titlebar: [f32; 4],
    pub sidebar: Option<[f32; 4]>,
    /// The collapsed icon rail (mutually exclusive with `sidebar`).
    pub rail: Option<[f32; 4]>,
    /// Where pane frames go; `PaneView::frame` is relative to its origin.
    pub panes: [f32; 4],
    pub statusbar: [f32; 4],
}

/// Titlebar flush with the window top (32 tall, no padding); sidebar, panes and statusbar keep
/// the window padding 10, spacing 8, statusbar 30, sidebar 280 (expanded) or icon rail 52 (collapsed), none when hidden. Sizes are
/// clamped so a tiny window never yields a negative rectangle.
pub fn layout(width: f32, height: f32, mode: SidebarMode) -> ShellLayout {
    let inner_w = (width - 2.0 * PAD).max(0.0);
    let inner_h = (height - 2.0 * PAD).max(0.0);
    let statusbar_h = STATUSBAR_H.min(inner_h);
    let status_y = PAD + inner_h - statusbar_h;
    let body_top = (TITLEBAR_H + SPACING).min(status_y);
    let body_bottom = (status_y - SPACING).max(body_top);
    let body_h = body_bottom - body_top;
    let (sidebar, rail, pane_left) = match mode {
        SidebarMode::Expanded => {
            let w = SIDEBAR_W.min(inner_w);
            (Some([PAD, body_top, w, body_h]), None, PAD + w + SPACING)
        }
        SidebarMode::Rail => {
            let w = RAIL_W.min(inner_w);
            (None, Some([PAD, body_top, w, body_h]), PAD + w + SPACING)
        }
        SidebarMode::Hidden => (None, None, PAD),
    };
    let panes_w = (PAD + inner_w - pane_left).max(0.0);
    ShellLayout {
        titlebar: [0.0, 0.0, width.max(0.0), TITLEBAR_H.min(height.max(0.0))],
        sidebar,
        rail,
        panes: [pane_left, body_top, panes_w, body_h],
        statusbar: [PAD, status_y, inner_w, statusbar_h],
    }
}

/// Narrowest pane area an open sidebar may leave.
const PANES_MIN_W: f32 = 600.0;

/// True when an open sidebar would squeeze the panes of a window `width` wide. A width of
/// zero means no frame has been drawn yet, which says nothing.
pub fn too_narrow_for_sidebar(width: f32) -> bool {
    width > 0.0 && width - 2.0 * PAD - SIDEBAR_W - SPACING < PANES_MIN_W
}

/// Pick the label for the active language.
pub(super) fn pick(zh: bool, en: &'static str, zh_text: &'static str) -> &'static str {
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
pub(super) struct ChromeButton {
    text: String,
    kind: ButtonKind,
    pub(super) action: UiAction,
}

impl ChromeButton {
    pub(super) fn new(text: &str, kind: ButtonKind, action: UiAction) -> Self {
        Self {
            text: text.to_owned(),
            kind,
            action,
        }
    }

    pub(super) fn width(&self, canvas: &mut Canvas<'_>) -> f32 {
        canvas.button_width(&self.text, self.kind)
    }

    pub(super) fn draw(&self, canvas: &mut Canvas<'_>, rect: [f32; 4]) {
        canvas.button(rect, &self.text, self.kind, self.action.clone());
    }
}

fn sidebar_toggle(mode: SidebarMode) -> ChromeButton {
    let text = if mode == SidebarMode::Expanded {
        "◧"
    } else {
        "☰"
    };
    ChromeButton::new(text, ButtonKind::Icon, UiAction::ToggleSidebar)
}

/// Where the titlebar controls sit. Computed once so drawing, hit registration and the popup
/// menus agree on the same rectangles.
pub(super) struct BarSlots {
    toggle: [f32; 4],
    brand: Option<[f32; 4]>,
    /// Y of the tab row (the tabs hang from the bar's top edge).
    tab_y: f32,
    tabs_x: f32,
    /// Per tab, in order; `None` = hidden because nothing smaller fits.
    tab_widths: Vec<Option<f32>>,
    new_tab: [f32; 4],
    pub(super) dropdown: [f32; 4],
    new_pane: [f32; 4],
    chip: Option<([f32; 4], String)>,
    pub(super) overflow: [f32; 4],
}

/// Lays out the bar `rect`: `☰`, optional brand, tabs with `+` and `▾` after the last visible
/// tab, then on the right the "needs you" chip and `⋯`. Caption buttons sit beyond `⋯` when
/// `custom_caption` is set; their 3×46 width is reserved here.
pub(super) fn bar_slots(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) -> BarSlots {
    let y = rect[1] + (rect[3] - CONTROL_H) / 2.0;
    let toggle_w = sidebar_toggle(model.sidebar_mode).width(canvas);
    let toggle = [rect[0] + TOGGLE_X, y, toggle_w, CONTROL_H];
    let mut x = toggle[0] + toggle_w + TAB_GAP;
    let brand = (rect[2] >= BRAND_MIN_W).then(|| {
        let w = canvas.painter.measure("CrewDesk", BRAND_SPEC).width;
        let slot = [x, rect[1], w, rect[3]];
        x += w + SPACING;
        slot
    });
    let caption_w = if model.custom_caption {
        3.0 * CAPTION_W
    } else {
        0.0
    };
    let right_end = rect[0] + rect[2] - caption_w - RIGHT_PAD;
    let overflow = [right_end - OVERFLOW_W, y, OVERFLOW_W, CONTROL_H];
    let new_pane_w = canvas.button_width(canvas.t("+ Pane", "+ 窗格"), ButtonKind::Metal);
    let new_pane = [overflow[0] - SPACING - new_pane_w, y, new_pane_w, CONTROL_H];
    let chip = if model.attention > 0 {
        let text = attention_text(canvas.zh, model.attention);
        let w = attention_chip_width(canvas, &text);
        Some(([new_pane[0] - SPACING - w, y, w, CONTROL_H], text))
    } else {
        None
    };
    let group_left = chip.as_ref().map_or(new_pane[0], |(r, _)| r[0]);
    // `+` and `▾` (plus their gap) are reserved after the tabs; see the proof in chrome_tests.
    let plus_w = NEWTAB_W + DROPDOWN_W + TAB_GAP;
    let tabs_avail = (group_left - SPACING - plus_w - x).max(0.0);
    let tab_widths = tab_widths(canvas, tabs_avail, &model.tabs);
    let used: f32 = tab_widths
        .iter()
        .copied()
        .flatten()
        .map(|w| w + TAB_GAP)
        .sum();
    let tabs_x = x;
    let plus_x = tabs_x + used;
    let tab_y = rect[1] + TAB_TOP;
    BarSlots {
        toggle,
        brand,
        tab_y,
        tabs_x,
        tab_widths,
        new_tab: [plus_x, tab_y, NEWTAB_W, TAB_H],
        dropdown: [plus_x + NEWTAB_W, tab_y, DROPDOWN_W, TAB_H],
        new_pane,
        chip,
        overflow,
    }
}

/// Titlebar: a `TitleDrag` hit over the whole bar comes first, so any pixel without a control
/// drags the window. While a dialog is open the controls are drawn dimmed without hits (only
/// the drag area and caption buttons stay live). The tooltip is drawn last, outside the clip.
pub fn titlebar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    canvas.fill(rect, c.muted, 0.0);
    // Bottom rule under the bar; the active tab paints over it so it reads as joined to the body.
    canvas.fill(
        [rect[0], rect[1] + rect[3] - 1.0, rect[2], 1.0],
        c.border,
        0.0,
    );
    canvas.hit(rect, UiAction::TitleDrag);
    paint::push_clip(canvas.scene, rect);
    let bar_hits = canvas.hits.len();
    let slots = bar_slots(canvas, rect, model);
    if let Some(brand) = slots.brand {
        canvas.label(brand, "CrewDesk", BRAND_SPEC, c.foreground);
    }
    sidebar_toggle(model.sidebar_mode).draw(canvas, slots.toggle);
    tab_strip(canvas, &slots, model);
    canvas.button(slots.new_tab, "+", ButtonKind::Ghost, UiAction::NewTab);
    canvas.button(
        slots.dropdown,
        "▾",
        ButtonKind::Ghost,
        UiAction::ToggleNewTabMenu,
    );
    if let Some((chip_rect, text)) = &slots.chip {
        attention_chip(canvas, *chip_rect, text);
    }
    canvas.button(
        slots.new_pane,
        canvas.t("+ Pane", "+ 窗格"),
        ButtonKind::Metal,
        UiAction::NewPane,
    );
    canvas.button(
        slots.overflow,
        "⋯",
        ButtonKind::Icon,
        UiAction::ToggleOverflowMenu,
    );
    if model.dialog != Dialog::None {
        canvas.hits.truncate(bar_hits);
        canvas.fill(rect, c.muted.with_alpha(0.5), 0.0);
    }
    paint::pop_clip(canvas.scene);
    titlebar_tooltip(canvas, rect, bar_hits, model);
}

/// Stable hue index (0..6) for a remote machine name: fnv1a(name) % 6. Indexes the six accent
/// tokens in [`host_color`].
pub(crate) fn host_hue(name: &str) -> u8 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash % 6) as u8
}

/// Strip colour for a remote tab: `[info, success, warning, danger, accent, primary]`.
fn host_color(colors: &ColorTokens, hue: u8) -> ThemeColor {
    let palette = [
        colors.info,
        colors.success,
        colors.warning,
        colors.danger,
        colors.accent,
        colors.primary,
    ];
    palette[usize::from(hue) % palette.len()]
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
pub(super) fn tooltip_text(zh: bool, action: &UiAction, model: &ChromeModel) -> Option<String> {
    let (en, zh_name, keys) =
        match action {
            UiAction::ToggleSidebar if model.sidebar_mode == SidebarMode::Expanded => {
                ("Collapse sidebar", "收合側邊欄", "Ctrl+Shift+B")
            }
            UiAction::ToggleSidebar => ("Expand sidebar", "展開側邊欄", "Ctrl+Shift+B"),
            UiAction::NewTab => ("New tab", "新分頁", "Ctrl+Shift+T"),
            UiAction::NewPane => ("New pane", "新窗格", "Alt+Shift+D"),
            UiAction::ToggleAutofocus => ("AutoFocus", "自動焦點", ""),
            UiAction::ToggleLanguage => ("Switch language", "切換語言", "Ctrl+Shift+L"),
            UiAction::OpenAbout => ("About", "關於", ""),
            UiAction::OpenQuit => ("Quit all sessions", "結束全部工作階段", ""),
            UiAction::NextAttention => ("Next agent", "下一位代理", "Ctrl+Shift+A"),
            UiAction::WindowMinimize => ("Minimize", "最小化", ""),
            UiAction::WindowToggleMaximize if model.maximized => ("Restore Down", "還原", ""),
            UiAction::WindowToggleMaximize => ("Maximize", "最大化", ""),
            UiAction::WindowClose => ("Close", "關閉", "Alt+F4"),
            UiAction::CloseTab(_) => ("Close tab", "關閉分頁", ""),
            UiAction::ToggleNewTabMenu => ("New tab menu", "新分頁選單", "Ctrl+Shift+Space"),
            UiAction::ToggleOverflowMenu => ("More", "更多", "Ctrl+Shift+P"),
            UiAction::SwitchTab(id) => {
                return model.tabs.iter().find(|tab| tab.tab_id == *id).map(|tab| {
                    match &tab.host {
                        Some(host) => format!("{} › {}", host.name, tab.title),
                        None => tab.title.clone(),
                    }
                });
            }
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
pub(super) fn titlebar_tooltip(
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
    let Some(text) = tooltip_text(canvas.zh, &action, model) else {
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
fn tab_strip(canvas: &mut Canvas<'_>, slots: &BarSlots, model: &ChromeModel) {
    let mut x = slots.tabs_x;
    for (tab, width) in model.tabs.iter().zip(&slots.tab_widths) {
        let Some(w) = *width else {
            continue;
        };
        draw_tab(canvas, [x, slots.tab_y, w, TAB_H], tab, model);
        x += w + TAB_GAP;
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

/// One tab. The active and hovered tabs are drawn as a top-rounded capsule: the rounded panel
/// is clipped to the tab rectangle so its bottom is flat and joins the body below. Remote tabs
/// get a coloured strip on top. The close × appears only on the active or hovered tab, when
/// the daemon can close tabs.
fn draw_tab(canvas: &mut Canvas<'_>, r: [f32; 4], tab: &TabModel, model: &ChromeModel) {
    let c = canvas.theme.colors;
    let hovered = canvas.hovered(r);
    let fill = if tab.active {
        Some(c.background)
    } else if hovered {
        Some(c.ghost_hover)
    } else {
        None
    };
    if let Some(fill) = fill {
        let edge = if tab.active { c.border } else { fill };
        paint::push_clip(canvas.scene, r);
        canvas.panel(
            [r[0], r[1], r[2], r[3] + TAB_RADIUS],
            fill,
            edge,
            TAB_RADIUS,
        );
        paint::pop_clip(canvas.scene);
    }
    if let Some(host) = &tab.host {
        let strip = [
            r[0] + TAB_RADIUS / 2.0,
            r[1],
            r[2] - TAB_RADIUS,
            HOST_STRIP_H,
        ];
        canvas.fill(strip, host_color(&c, host.hue), 0.0);
    }
    let agent = model
        .agents
        .iter()
        .find(|a| a.tab_id == tab.tab_id && a.agent.is_some());
    let state = tab.state.unwrap_or_default();
    let dot_color = state_color(canvas.theme, state);
    let fg = if model.window_focused {
        c.foreground
    } else {
        c.muted_foreground
    };
    if r[2] >= TAB_PAD {
        let glyph = match agent.and_then(|a| a.agent.as_deref()) {
            Some("claude") => "C",
            Some("codex") => "X",
            Some("agy" | "antigravity") => "A",
            Some(_) => "@",
            None => ">",
        };
        canvas.label_centered(
            [r[0] + 8.0, r[1], 16.0, r[3]],
            glyph,
            TextSpec::ui(SMALL_SIZE).bold(),
            c.muted_foreground,
        );
        canvas.label_centered(
            [r[0] + r[2] - 4.0 - CLOSE_BTN - 2.0 - 14.0, r[1], 14.0, r[3]],
            super::theme::state_glyph(state),
            TextSpec {
                face: Face::Symbol,
                ..TextSpec::ui(SMALL_SIZE)
            },
            dot_color,
        );
    }
    draw_tab_title(canvas, r, tab, fg);
    canvas.hit(r, UiAction::SwitchTab(tab.tab_id));
    let show_close = model.can_close_tab && (tab.active || hovered);
    if show_close {
        let close = [
            r[0] + r[2] - 4.0 - CLOSE_BTN,
            r[1] + (r[3] - CLOSE_BTN) / 2.0,
            CLOSE_BTN,
            CLOSE_BTN,
        ];
        if canvas.hovered(close) {
            canvas.panel(
                close,
                c.ghost_pressed,
                c.ghost_pressed,
                canvas.theme.radii.sm,
            );
        }
        canvas.label_centered(close, "×", TextSpec::ui(UI_SIZE), c.muted_foreground);
        canvas.hit(close, UiAction::CloseTab(tab.tab_id));
    }
}

/// Title elided to the tab's text slot; on a wide remote tab a muted `· host` suffix is kept
/// on the right and the title yields the space.
fn draw_tab_title(canvas: &mut Canvas<'_>, r: [f32; 4], tab: &TabModel, fg: ThemeColor) {
    let c = canvas.theme.colors;
    let mut text_w = (r[2] - TAB_PAD).max(0.0);
    if let Some(host) = tab.host.as_ref().filter(|_| r[2] >= HOST_NAME_MIN_W) {
        let suffix = format!(" · {}", host.name);
        let spec = TextSpec::ui(SMALL_SIZE);
        let suffix_w = canvas.painter.measure(&suffix, spec).width.min(text_w);
        let x = r[0] + TAB_TEXT_X + text_w - suffix_w;
        canvas.label([x, r[1], suffix_w, r[3]], &suffix, spec, c.muted_foreground);
        text_w -= suffix_w;
    }
    let title_rect = [r[0] + TAB_TEXT_X, r[1], text_w, r[3]];
    canvas.label(title_rect, &tab.title, TextSpec::ui(UI_SIZE), fg);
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

/// Centred message for a tab with no panes, or while there is no daemon to show one. An
/// empty tab also gets the button that fills it.
pub fn empty_panes(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let zh = canvas.zh;
    let connected = model.connection == "connected";
    let text = match model.connection {
        _ if model.connection_lost => pick(
            zh,
            "Connection to the CrewDesk daemon lost",
            "與 CrewDesk 常駐程式的連線中斷",
        ),
        "disconnected" | "unavailable" => pick(
            zh,
            "Cannot connect to the CrewDesk daemon",
            "無法連線 CrewDesk 常駐程式",
        ),
        _ => empty_panes_message(zh, connected),
    };
    let color = canvas.theme.colors.muted_foreground;
    if !connected {
        canvas.label_centered(rect, text, TextSpec::ui(UI_SIZE), color);
        return;
    }
    let middle = rect[1] + rect[3] / 2.0;
    let line = [rect[0], middle - CONTROL_H, rect[2], CONTROL_H];
    canvas.label_centered(line, text, TextSpec::ui(UI_SIZE), color);
    // A new tab needs no pane to split, so it always works here.
    let button = ChromeButton::new(
        pick(zh, "+ New tab", "+ 新分頁"),
        ButtonKind::Accent,
        UiAction::NewTab,
    );
    let w = button.width(canvas).min(rect[2]);
    button.draw(
        canvas,
        [
            rect[0] + (rect[2] - w) / 2.0,
            middle + SPACING,
            w,
            CONTROL_H,
        ],
    );
}

/// The connection chip's word. A connection that was lost says so while it is retried.
pub fn connection_label(zh: bool, connection: &'static str, lost: bool) -> &'static str {
    if lost {
        return pick(zh, "connection lost", "連線中斷");
    }
    match connection {
        "connected" => pick(zh, "connected", "已連線"),
        "connecting" => pick(zh, "connecting", "連線中"),
        "disconnected" => pick(zh, "disconnected", "已中斷"),
        "unavailable" => pick(zh, "unavailable", "無法使用"),
        other => other,
    }
}

/// The daemon's AutoFocus value as shown; only on and off have words of their own.
pub(super) fn autofocus_word(zh: bool, value: &str) -> &str {
    match value {
        "on" if zh => "開",
        "off" if zh => "關",
        other => other,
    }
}

/// Bottom strip: connection, AutoFocus, font and agent count on the left; the notice and the
/// keyboard hint and version on the right. The AutoFocus switch and the notice are clickable.
pub fn statusbar(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    canvas.panel(rect, c.surface, c.border, radius);
    paint::push_clip(canvas.scene, rect);
    let mut x = status_chips(canvas, rect, model);
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    let version_spec = TextSpec::ui(TINY_SIZE + 1.0);
    let version_w = canvas.painter.measure(version, version_spec).width;
    let notice_min = if model.notice.is_empty() {
        0.0
    } else {
        canvas.painter.measure("…", TextSpec::ui(SMALL_SIZE)).width + CHIP_GAP
    };
    let version_x = rect[0] + rect[2] - PAD - version_w;
    let show_version = version_x >= x + CHIP_GAP + notice_min;
    let content_right = if show_version {
        version_x - CHIP_GAP
    } else {
        rect[0] + rect[2] - PAD
    };
    // Notices keep priority. Otherwise show the visible-pane states while reserving
    // room for the existing shortcut hint; excess states remain in the sidebar.
    if model.notice.is_empty() {
        let hint = canvas
            .painter
            .measure(hint_text(canvas.zh), TextSpec::ui(TINY_SIZE + 1.0))
            .width;
        let limit = content_right - hint.min(rect[2] * 0.45) - CHIP_GAP;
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
    let content_rect = [rect[0], rect[1], content_right - rect[0] + PAD, rect[3]];
    status_text(canvas, content_rect, x, &model.notice);
    if show_version {
        canvas.label(
            [version_x, rect[1], version_w, rect[3]],
            version,
            version_spec,
            c.muted_foreground,
        );
    }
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
        _ if model.connection_lost => c.warning,
        "connected" => c.success,
        "connecting" => c.info,
        _ => c.warning,
    };
    let conn = connection_label(canvas.zh, model.connection, model.connection_lost);
    let conn_w = canvas.chip_width(conn);
    canvas.chip([x, chip_y, conn_w, CHIP_H], conn_color, conn);
    x += conn_w + CHIP_GAP;
    let af_text = format!(
        "{}{}",
        canvas.t("AutoFocus ", "自動焦點 "),
        autofocus_word(canvas.zh, &model.autofocus)
    );
    let af_color = if model.autofocus == "off" {
        c.muted_foreground
    } else {
        c.info
    };
    let af_w = canvas.chip_width(&af_text);
    let af_rect = [x, chip_y, af_w, CHIP_H];
    canvas.chip(af_rect, af_color, &af_text);
    if let Some(hit) = visible(af_rect, rect) {
        if canvas.hovered(hit) {
            canvas.panel(
                af_rect,
                c.ghost_hover
                    .with_alpha(if canvas.pointer.pressed { 0.5 } else { 0.2 }),
                c.ring,
                CHIP_H / 2.0,
            );
        }
        canvas.hit(hit, UiAction::ToggleAutofocus);
    }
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
/// A click opens it in full.
fn draw_notice(canvas: &mut Canvas<'_>, area: [f32; 4], text: &str) {
    let spec = TextSpec::ui(SMALL_SIZE);
    let natural = canvas.painter.measure(text, spec).width;
    let w = natural.min(area[2]);
    let x = area[0] + area[2] - w;
    let c = canvas.theme.colors;
    let rect = [x, area[1], w, area[3]];
    if canvas.hovered(rect) {
        let alpha = if canvas.pointer.pressed { 0.5 } else { 0.2 };
        let radius = canvas.theme.radii.sm;
        canvas.panel(rect, c.ghost_hover.with_alpha(alpha), c.ring, radius);
    }
    canvas.label(rect, text, spec, c.warning);
    canvas.hit(rect, UiAction::ShowNotice);
}

#[cfg(test)]
#[path = "chrome_tests.rs"]
mod tests;
