//! Modal dialogs drawn over the window: close pane or tab, quit, about, rename, settings and
//! machines. `dialog_parts` builds the content, `fit_parts` shrinks it, `dialog` draws the card.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, UI_SIZE, UiAction};
use super::chrome::{BRAND_SIZE, CONTROL_H, ChromeButton, SPACING, pick};
use super::model::{ChromeModel, Dialog, RenameField};
use super::paint::{self, TextSpec};
use super::theme::to_color;

pub(super) const DIALOG_MARGIN: f32 = 20.0;
pub(super) const DIALOG_MAX_W: f32 = 420.0;
pub(super) const DIALOG_PAD: f32 = 16.0;
const DIALOG_GAP: f32 = 12.0;
const TITLE_H: f32 = 22.0;
const LINE_H: f32 = 18.0;
const FIELD_H: f32 = 32.0;
const FIELD_INSET: f32 = 8.0;
const CARET_W: f32 = 1.0;
const BACKDROP_ALPHA: f32 = 0.7;

/// One line of dialog content. The tone picks its font and colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tone {
    Title,
    Body,
    Muted,
    Danger,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum DialogPart {
    Line(String, Tone),
    Field(RenameField),
    Invite(crate::net::setup::Invite),
    Device(String, ChromeButton),
    Buttons(Vec<ChromeButton>),
}

fn part_height(part: &DialogPart) -> f32 {
    match part {
        DialogPart::Line(_, Tone::Title) => TITLE_H,
        DialogPart::Line(..) => LINE_H,
        DialogPart::Field(_) => FIELD_H,
        DialogPart::Invite(_) => 4.0 * LINE_H,
        DialogPart::Device(..) | DialogPart::Buttons(_) => CONTROL_H,
    }
}

/// Columns a wrapped line may take; a non-ASCII character counts two.
const WRAP_COLUMNS: usize = 52;

/// Break `text` into lines of at most `columns`, at a space where there is one. Nothing
/// but the spaces at a break is dropped.
pub(super) fn wrap_columns(text: &str, columns: usize) -> Vec<String> {
    let wide = |c: char| if c.is_ascii() { 1 } else { 2 };
    let mut lines = Vec::new();
    for source in text.lines() {
        let (mut line, mut width) = (String::new(), 0);
        for c in source.chars() {
            while width + wide(c) > columns && !line.is_empty() {
                // Carry the unfinished word over, unless it fills the line by itself.
                let carry = match line.rfind(' ') {
                    Some(at) if c != ' ' && at > 0 && at + 1 < line.len() => line.split_off(at + 1),
                    _ => String::new(),
                };
                lines.push(std::mem::replace(&mut line, carry).trim_end().to_owned());
                width = line.chars().map(wide).sum();
            }
            if c != ' ' || !line.is_empty() || lines.is_empty() {
                line.push(c);
                width += wide(c);
            }
        }
        if !line.trim().is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// The content of each dialog, in top-to-bottom order. Errors are wrapped, never cut.
pub(super) fn dialog_parts(zh: bool, dialog: &Dialog) -> Vec<DialogPart> {
    let mut wrapped = Vec::new();
    for part in unwrapped_parts(zh, dialog) {
        match part {
            DialogPart::Line(text, Tone::Danger) => wrapped.extend(
                wrap_columns(&text, WRAP_COLUMNS)
                    .into_iter()
                    .map(|line| DialogPart::Line(line, Tone::Danger)),
            ),
            part => wrapped.push(part),
        }
    }
    wrapped
}

/// The button focused when `dialog` opens: never one that ends or removes anything. A
/// dialog with a text field starts in the field.
pub(super) fn default_focus(dialog: &Dialog) -> Option<UiAction> {
    matches!(
        dialog,
        Dialog::Quit
            | Dialog::RestartHub { .. }
            | Dialog::ClosePane { .. }
            | Dialog::CloseTab { .. }
            | Dialog::About
            | Dialog::Settings
            | Dialog::Notice(_)
    )
    .then_some(UiAction::CloseDialog)
}

/// The buttons keys can reach, in reading order. Disabled ones are left out, and so are a
/// controller's "Edit" buttons while its fields are stops of their own.
pub(super) fn focusable(zh: bool, dialog: &Dialog) -> Vec<UiAction> {
    let editing = matches!(dialog, Dialog::Controller(panel) if panel.editing());
    let mut actions = Vec::new();
    for part in dialog_parts(zh, dialog) {
        match part {
            DialogPart::Buttons(buttons) => {
                actions.extend(buttons.into_iter().map(|button| button.action));
            }
            DialogPart::Device(_, button) => actions.push(button.action),
            _ => {}
        }
    }
    actions.retain(|action| match action {
        UiAction::Swallow => false,
        UiAction::Controller(super::controller::Action::Field(_)) => !editing,
        _ => true,
    });
    actions
}

/// Scroll a dialog that can scroll until the button `focus` names is in view.
pub(super) fn reveal(
    dialog: &mut Dialog,
    offset: &mut f32,
    window_height: f32,
    focus: &UiAction,
    zh: bool,
) {
    let parts = dialog_parts(zh, dialog);
    let scroll = match dialog {
        Dialog::Lan(state) => &mut state.scroll,
        Dialog::Controller(panel) => &mut panel.scroll,
        Dialog::Notice(_) | Dialog::About => offset,
        _ => return,
    };
    // The title and the last row stay put; the rest is what scrolls.
    let Some(body) = parts.get(1..parts.len().saturating_sub(1)) else {
        return;
    };
    let body_height = (window_height - super::chrome::TITLEBAR_H).max(0.0);
    let available = (body_height - 2.0 * DIALOG_MARGIN).max(0.0);
    let card = card_height(&parts).min(available);
    let view = (card - 2.0 * DIALOG_PAD - TITLE_H - CONTROL_H - 2.0 * DIALOG_GAP).max(0.0);
    let mut top = 0.0;
    for part in body {
        let height = part_height(part);
        let holds = match part {
            DialogPart::Buttons(buttons) => buttons.iter().any(|b| b.action == *focus),
            DialogPart::Device(_, button) => button.action == *focus,
            _ => false,
        };
        if holds {
            *scroll = scroll.min(top).max(top + height - view).max(0.0);
            return;
        }
        top += height + DIALOG_GAP;
    }
}

/// The full status-bar message, with a way to clear it.
fn notice_parts(zh: bool, text: &str) -> Vec<DialogPart> {
    let mut parts = vec![DialogPart::Line(
        pick(zh, "Message", "訊息").into(),
        Tone::Title,
    )];
    parts.extend(
        wrap_columns(text, WRAP_COLUMNS)
            .into_iter()
            .map(|line| DialogPart::Line(line, Tone::Body)),
    );
    parts.push(DialogPart::Buttons(vec![
        ChromeButton::new(
            pick(zh, "Dismiss", "清除"),
            ButtonKind::Ghost,
            UiAction::DismissNotice,
        ),
        ChromeButton::new(
            pick(zh, "Close", "關閉"),
            ButtonKind::Metal,
            UiAction::CloseDialog,
        ),
    ]));
    parts
}

fn unwrapped_parts(zh: bool, dialog: &Dialog) -> Vec<DialogPart> {
    match dialog {
        Dialog::None => Vec::new(),
        Dialog::Notice(text) => notice_parts(zh, text),
        Dialog::CloseTab {
            tab_id,
            title,
            panes,
            is_last,
        } => close_tab_parts(zh, *tab_id, title, *panes, *is_last),
        Dialog::Quit => quit_parts(zh),
        Dialog::RestartHub { .. } => vec![
            DialogPart::Line(
                pick(zh, "Restart CrewDesk Hub?", "重啟 CrewDesk Hub？").into(),
                Tone::Title,
            ),
            DialogPart::Line(
                pick(
                    zh,
                    "All local pane processes will stop.",
                    "所有本機窗格的執行程序都會停止。",
                )
                .into(),
                Tone::Danger,
            ),
            DialogPart::Line(
                pick(
                    zh,
                    "Unsaved terminal input will be lost.",
                    "未儲存的終端輸入將會遺失。",
                )
                .into(),
                Tone::Danger,
            ),
            DialogPart::Line(
                pick(
                    zh,
                    "Layout is saved if persistence is enabled.",
                    "啟用持久化時會儲存版面配置。",
                )
                .into(),
                Tone::Body,
            ),
            DialogPart::Line(
                pick(zh, "This window stays open.", "此視窗會保持開啟。").into(),
                Tone::Body,
            ),
            DialogPart::Buttons(vec![
                cancel_button(zh),
                ChromeButton::new(
                    pick(zh, "Restart", "重新啟動"),
                    ButtonKind::Accent,
                    UiAction::ConfirmRestartHub,
                ),
            ]),
        ],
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
            DialogPart::Buttons(vec![ChromeButton::new(
                pick(zh, "LAN access…", "區網連線…"),
                ButtonKind::Ghost,
                UiAction::OpenLan,
            )]),
            DialogPart::Buttons(vec![cancel_button(zh)]),
        ],
        Dialog::Machines(state) => super::lan::machines_parts(zh, state),
        Dialog::Lan(state) => super::lan::hub_parts(zh, state),
        Dialog::Controller(panel) => super::controller::parts(zh, panel),
        Dialog::Launch(state) => super::launch::dialog_parts(zh, state),
        Dialog::Rename(field) => rename_parts(zh, pick(zh, "Rename tab", "重新命名分頁"), field),
        Dialog::RenameWorkspace(field) => {
            let title = pick(zh, "Rename workspace", "重新命名工作區");
            rename_parts(zh, title, field)
        }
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

/// Warning shown when the tab is the last one: the daemon exits with it. One string per line,
/// because labels elide instead of wrapping and the card is 420 px wide.
const LAST_TAB_EN: [&str; 3] = [
    "This is the last tab.",
    "Closing it stops CrewDesk's background service",
    "and clears saved sessions.",
];
const LAST_TAB_ZH: [&str; 3] = [
    "這是最後一個分頁。",
    "關閉後會停止 CrewDesk 背景服務，",
    "並清除已保存的工作階段。",
];

fn close_tab_parts(
    zh: bool,
    tab_id: u64,
    title: &str,
    panes: Option<usize>,
    is_last: bool,
) -> Vec<DialogPart> {
    let heading = if zh {
        format!("關閉分頁「{title}」？")
    } else {
        format!("Close tab \"{title}\"?")
    };
    let body = pick(
        zh,
        "Its processes stop and all of its panes close.",
        "會停止此分頁所有窗格的程式並關閉窗格。",
    );
    // No danger button kind exists; the accent button matches the close-pane dialog.
    let close = ChromeButton::new(
        pick(zh, "Close tab", "關閉分頁"),
        ButtonKind::Accent,
        UiAction::ConfirmCloseTab(tab_id),
    );
    let mut parts = vec![
        DialogPart::Line(heading, Tone::Title),
        DialogPart::Line(body.into(), Tone::Body),
    ];
    if let Some(count) = panes {
        let line = if zh {
            format!("窗格數：{count}")
        } else {
            format!("Panes: {count}")
        };
        parts.push(DialogPart::Line(line, Tone::Muted));
    }
    // Danger lines are never dropped by `fit_parts`, so the warning survives small windows.
    if is_last {
        parts.extend(
            last_tab_lines(zh)
                .iter()
                .map(|line| DialogPart::Line((*line).into(), Tone::Danger)),
        );
    }
    parts.push(DialogPart::Buttons(vec![cancel_button(zh), close]));
    parts
}

/// The last-tab warning lines in the active language.
pub(super) fn last_tab_lines(zh: bool) -> &'static [&'static str] {
    if zh { &LAST_TAB_ZH } else { &LAST_TAB_EN }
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

pub(super) fn about_parts(zh: bool) -> Vec<DialogPart> {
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

fn rename_parts(zh: bool, title: &str, field: &RenameField) -> Vec<DialogPart> {
    let mut parts = vec![
        DialogPart::Line(title.into(), Tone::Title),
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
pub(super) fn fit_parts(mut parts: Vec<DialogPart>, available: f32) -> Vec<DialogPart> {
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

pub(super) fn card_height(parts: &[DialogPart]) -> f32 {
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
    let available = (window[3] - 2.0 * DIALOG_MARGIN).max(0.0);
    let scroll = match &model.dialog {
        Dialog::Lan(state) => Some(state.scroll),
        Dialog::Controller(panel) => Some(panel.scroll),
        // Dropping lines, as `fit_parts` does, would cut the message.
        Dialog::Notice(_) | Dialog::About => Some(model.dialog_scroll),
        _ => None,
    };
    let scrolling = scroll.is_some();
    let parts = if scrolling {
        parts
    } else {
        fit_parts(parts, available)
    };
    let card_h = if scrolling {
        card_height(&parts).min(available)
    } else {
        card_height(&parts)
    };
    let card_x = window[0] + ((window[2] - card_w) / 2.0).max(0.0);
    let card_y = window[1] + ((window[3] - card_h) / 2.0).max(0.0);
    let card = [card_x, card_y, card_w, card_h];
    let radius = canvas.theme.radii.lg;
    canvas.panel(card, c.surface_overlay, c.border, radius);
    canvas.hit(card, UiAction::Swallow);
    let start = canvas.hits.len();
    let caret = match scroll {
        Some(scroll) => draw_scrollable(canvas, card, &parts, scroll),
        None => draw_parts(canvas, card, &parts),
    };
    if let Some(focus) = &model.dialog_focus {
        draw_focus(canvas, start, focus);
    }
    caret
}

/// Outline the focused button, found among the card's own hits.
fn draw_focus(canvas: &mut Canvas<'_>, start: usize, focus: &UiAction) {
    let shown = canvas.hits[start..]
        .iter()
        .rev()
        .find(|hit| hit.action == *focus && hit.rect[2] > 0.0 && hit.rect[3] > 0.0)
        .map(|hit| hit.rect);
    if let Some([x, y, w, h]) = shown {
        let ink = canvas.theme.colors.foreground;
        let radius = canvas.theme.radii.md;
        paint::framed(
            canvas.scene,
            [x - 2.0, y - 2.0, w + 4.0, h + 4.0],
            to_color(ink.with_alpha(0.0)),
            radius,
            (2.0, to_color(ink)),
        );
    }
}

/// LAN content can exceed the minimum window height. Title and Close remain fixed;
/// clip both painting and hit testing so hidden device actions cannot be clicked.
fn draw_scrollable(
    canvas: &mut Canvas<'_>,
    card: [f32; 4],
    parts: &[DialogPart],
    scroll: f32,
) -> Option<[f32; 4]> {
    let inner_w = (card[2] - 2.0 * DIALOG_PAD).max(0.0);
    let x = card[0] + DIALOG_PAD;
    let title = [x, card[1] + DIALOG_PAD, inner_w, TITLE_H];
    let footer = [
        x,
        card[1] + card[3] - DIALOG_PAD - CONTROL_H,
        inner_w,
        CONTROL_H,
    ];
    let (first, rest) = parts.split_first()?;
    let (last, body) = rest.split_last()?;
    if let DialogPart::Line(text, tone) = first {
        draw_line(canvas, title, text, *tone);
    }
    let viewport = [
        x,
        title[1] + TITLE_H + DIALOG_GAP,
        inner_w,
        (footer[1] - title[1] - TITLE_H - 2.0 * DIALOG_GAP).max(0.0),
    ];
    let content_h = card_height(body) - 2.0 * DIALOG_PAD;
    let max = (content_h - viewport[3]).max(0.0);
    let scroll = scroll.clamp(0.0, max);
    paint::push_clip(canvas.scene, viewport);
    let start = canvas.hits.len();
    let caret = draw_parts(
        canvas,
        [
            x - DIALOG_PAD,
            viewport[1] - scroll - DIALOG_PAD,
            inner_w + 2.0 * DIALOG_PAD,
            content_h,
        ],
        body,
    );
    paint::pop_clip(canvas.scene);
    for hit in &mut canvas.hits[start..] {
        let right = (hit.rect[0] + hit.rect[2]).min(viewport[0] + viewport[2]);
        let bottom = (hit.rect[1] + hit.rect[3]).min(viewport[1] + viewport[3]);
        hit.rect[0] = hit.rect[0].max(viewport[0]);
        hit.rect[1] = hit.rect[1].max(viewport[1]);
        hit.rect[2] = (right - hit.rect[0]).max(0.0);
        hit.rect[3] = (bottom - hit.rect[1]).max(0.0);
    }
    if max > 0.0 {
        let thumb_h = (viewport[3] * viewport[3] / content_h).max(12.0);
        let y = viewport[1] + (viewport[3] - thumb_h) * scroll / max;
        canvas.fill(
            [x + inner_w + 6.0, y, 3.0, thumb_h],
            canvas.theme.colors.muted_foreground,
            1.5,
        );
    }
    if let DialogPart::Buttons(buttons) = last {
        draw_buttons(canvas, footer, buttons);
    }
    caret
}

/// Wheel and PageUp/PageDown exclude the title bar, just like host's dialog body.
pub(super) fn scroll_lan(dialog: &mut Dialog, window_height: f32, delta: f32, zh: bool) -> bool {
    let parts = dialog_parts(zh, dialog);
    let scroll = match dialog {
        Dialog::Lan(state) => &mut state.scroll,
        Dialog::Controller(panel) => &mut panel.scroll,
        _ => return false,
    };
    scroll_by(scroll, &parts, window_height, delta)
}

/// The same for a dialog that is only text, whose offset lives in the host.
pub(super) fn scroll_text(
    dialog: &Dialog,
    offset: &mut f32,
    window_height: f32,
    delta: f32,
    zh: bool,
) -> bool {
    matches!(dialog, Dialog::Notice(_) | Dialog::About)
        && scroll_by(offset, &dialog_parts(zh, dialog), window_height, delta)
}

fn scroll_by(offset: &mut f32, parts: &[DialogPart], window_height: f32, delta: f32) -> bool {
    let body_height = (window_height - super::chrome::TITLEBAR_H).max(0.0);
    let available = (body_height - 2.0 * DIALOG_MARGIN).max(0.0);
    let max = (card_height(parts) - available).max(0.0);
    let next = (*offset - delta).clamp(0.0, max);
    let changed = next != *offset;
    *offset = next;
    changed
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
            DialogPart::Invite(invite) => draw_invite(canvas, rect, invite),
            DialogPart::Device(name, button) => {
                let width = button.width(canvas);
                draw_line(
                    canvas,
                    [
                        rect[0],
                        rect[1],
                        (rect[2] - width - SPACING).max(0.0),
                        rect[3],
                    ],
                    name,
                    Tone::Body,
                );
                button.draw(canvas, [rect[0] + rect[2] - width, rect[1], width, rect[3]]);
            }
            DialogPart::Buttons(buttons) => draw_buttons(canvas, rect, buttons),
        }
        y += rect[3];
    }
    caret
}

/// Wrap the complete ASCII connection string without ellipsis; Copy uses the original
/// unbroken string, never these visual line breaks. SocketAddr bounds it to four rows.
fn draw_invite(canvas: &mut Canvas<'_>, rect: [f32; 4], invite: &crate::net::setup::Invite) {
    let text = invite.connection_string();
    for (row, chunk) in text.as_bytes().chunks(40).enumerate() {
        if let Ok(line) = std::str::from_utf8(chunk) {
            canvas.label(
                [rect[0], rect[1] + row as f32 * LINE_H, rect[2], LINE_H],
                line,
                TextSpec::mono(SMALL_SIZE),
                canvas.theme.colors.foreground,
            );
        }
    }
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
