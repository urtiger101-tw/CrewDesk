//! Popup menus of the titlebar: the `▾` new-tab menu and the `⋯` overflow menu. Holds the row
//! model, the anchor rectangle and the drawing; `chrome.rs` re-exports the entry points.
use super::canvas::{Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::chrome::{HEADER_SIZE, TITLEBAR_H, bar_slots, pick};
use super::model::{
    ChromeModel, ContextTarget, Dialog, MenuKind, NewTabEntry, NewTabMenu, SidebarMode,
};
use super::paint::{Face, TextSpec};

pub(super) const MENU_W: f32 = 260.0;
pub(super) const MENU_ROW_H: f32 = 28.0;
pub(super) const MENU_HEADER_H: f32 = 22.0;
const MENU_SEP_H: f32 = 9.0;
pub(super) const MENU_PAD: f32 = 4.0;
pub(super) const MENU_GAP: f32 = 2.0;

/// One selectable popup-menu row. `action` is what running the row does; the drawn hit is
/// `SelectMenuItem(i)`, which resolves to this same action (see `Host::select_menu_item`).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: String,
    pub shortcut: Option<String>,
    pub action: UiAction,
    /// Disabled rows are drawn dimmed and register no hit.
    pub enabled: bool,
    pub separator_before: bool,
    /// Drawn in the danger colour (Quit).
    pub danger: bool,
    /// Drawn with a leading check mark (AutoFocus is on).
    pub checked: bool,
}

/// A menu row as drawn: a machine heading (never selectable) or a selectable item.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuRow {
    Header(String),
    Item(MenuItem),
}

fn plain_item(label: &str, action: UiAction) -> MenuItem {
    MenuItem {
        label: label.to_owned(),
        shortcut: None,
        action,
        enabled: true,
        separator_before: false,
        danger: false,
        checked: false,
    }
}

/// Footer shared by both menus: Settings and Machines, after a separator.
fn footer_rows(zh: bool) -> [MenuRow; 2] {
    let settings = MenuItem {
        separator_before: true,
        ..plain_item(pick(zh, "Settings…", "設定…"), UiAction::OpenSettings)
    };
    [
        MenuRow::Item(settings),
        MenuRow::Item(plain_item(
            pick(zh, "Machines…", "機器…"),
            UiAction::OpenMachines,
        )),
    ]
}

/// `▾` menu: one heading per machine (first-seen order), each followed by its entries.
fn new_tab_rows(zh: bool, menu: &NewTabMenu) -> Vec<MenuRow> {
    let mut machines: Vec<&str> = Vec::new();
    for entry in &menu.entries {
        if !machines.contains(&entry.machine.as_str()) {
            machines.push(&entry.machine);
        }
    }
    let mut rows = Vec::new();
    for machine in machines {
        rows.push(MenuRow::Header(machine.to_owned()));
        for entry in menu.entries.iter().filter(|e| e.machine == machine) {
            rows.push(MenuRow::Item(entry_item(entry)));
        }
    }
    rows.extend(footer_rows(zh));
    rows
}

fn entry_item(entry: &NewTabEntry) -> MenuItem {
    let label = match entry.agent.as_deref() {
        Some(glyph) if !glyph.is_empty() => format!("{glyph}  {}", entry.profile),
        _ => entry.profile.clone(),
    };
    MenuItem {
        shortcut: (entry.id == "local:default").then(|| "Ctrl+Shift+T".to_owned()),
        enabled: entry.enabled,
        ..plain_item(&label, UiAction::NewTabFrom(entry.id.clone()))
    }
}

/// `⋯` menu: new pane, AutoFocus, language, footer, About, then Quit in danger colour.
fn overflow_rows(
    zh: bool,
    autofocus: &str,
    can_restart_hub: bool,
    sidebar: SidebarMode,
) -> Vec<MenuRow> {
    let af_label = format!(
        "{}{}",
        pick(zh, "AutoFocus: ", "自動焦點："),
        super::chrome::autofocus_word(zh, autofocus)
    );
    let af = MenuItem {
        checked: autofocus != "off",
        ..plain_item(&af_label, UiAction::ToggleAutofocus)
    };
    let language = MenuItem {
        shortcut: Some("Ctrl+Shift+L".into()),
        ..plain_item(
            pick(zh, "Switch language", "切換語言"),
            UiAction::ToggleLanguage,
        )
    };
    let new_pane = MenuItem {
        shortcut: Some("Alt+Shift+D".into()),
        ..plain_item(pick(zh, "New pane", "新窗格"), UiAction::NewPane)
    };
    let quit = MenuItem {
        separator_before: true,
        danger: true,
        ..plain_item(
            pick(zh, "Quit all sessions", "結束全部工作階段"),
            UiAction::OpenQuit,
        )
    };
    let sidebar_row = if sidebar == SidebarMode::Hidden {
        plain_item(
            pick(zh, "Show sidebar", "顯示側邊欄"),
            UiAction::SetSidebar(SidebarMode::Expanded),
        )
    } else {
        plain_item(
            pick(zh, "Hide sidebar", "隱藏側邊欄"),
            UiAction::SetSidebar(SidebarMode::Hidden),
        )
    };
    let mut rows = vec![
        MenuRow::Item(new_pane),
        MenuRow::Item(af),
        MenuRow::Item(language),
        MenuRow::Item(sidebar_row),
        MenuRow::Item(plain_item(
            pick(zh, "Launch subagent…", "啟動子代理…"),
            UiAction::OpenLaunch,
        )),
        MenuRow::Item(plain_item(
            pick(zh, "Controller…", "中控…"),
            UiAction::OpenController,
        )),
    ];
    rows.extend(footer_rows(zh));
    rows.push(MenuRow::Item(plain_item(
        pick(zh, "About", "關於"),
        UiAction::OpenAbout,
    )));
    rows.push(MenuRow::Item(MenuItem {
        enabled: can_restart_hub,
        ..plain_item(
            pick(zh, "Restart CrewDesk Hub…", "重啟 CrewDesk Hub…"),
            UiAction::OpenRestartHub,
        )
    }));
    rows.push(MenuRow::Item(quit));
    rows
}

pub(super) fn menu_rows(kind: MenuKind, model: &ChromeModel) -> Vec<MenuRow> {
    match kind {
        MenuKind::NewTab => new_tab_rows(model.zh, &model.new_tab_menu),
        MenuKind::Overflow => overflow_rows(
            model.zh,
            &model.autofocus,
            model.can_restart_hub,
            model.sidebar_mode,
        ),
        MenuKind::Context { target, .. } => {
            let zh = model.zh;
            let mut items = match target {
                ContextTarget::Pane(id) => {
                    let live = model.agents.iter().any(|agent| agent.pane_id == id);
                    vec![
                        MenuItem {
                            enabled: live && model.copy_pane == Some(id),
                            shortcut: Some("Ctrl+Shift+C".into()),
                            ..plain_item(pick(zh, "Copy", "複製"), UiAction::CopyPane(id))
                        },
                        MenuItem {
                            enabled: live,
                            shortcut: Some("Ctrl+V".into()),
                            ..plain_item(pick(zh, "Paste", "貼上"), UiAction::PastePane(id))
                        },
                        MenuItem {
                            enabled: live,
                            separator_before: true,
                            ..plain_item(
                                pick(zh, "New pane here", "在此新增窗格"),
                                UiAction::NewPaneAt(id),
                            )
                        },
                        MenuItem {
                            enabled: live,
                            danger: true,
                            ..plain_item(
                                pick(zh, "Close pane…", "關閉窗格…"),
                                UiAction::ClosePane(id),
                            )
                        },
                    ]
                }
                ContextTarget::Tab(id) => {
                    let live = model.tabs.iter().any(|tab| tab.tab_id == id);
                    vec![
                        plain_item(pick(zh, "New tab", "新增分頁"), UiAction::NewTab),
                        MenuItem {
                            enabled: live,
                            ..plain_item(
                                pick(zh, "Rename tab…", "重新命名分頁…"),
                                UiAction::RenameTab(id),
                            )
                        },
                        MenuItem {
                            enabled: live && model.can_close_tab,
                            danger: true,
                            separator_before: true,
                            ..plain_item(
                                pick(zh, "Close tab…", "關閉分頁…"),
                                UiAction::CloseTab(id),
                            )
                        },
                    ]
                }
                ContextTarget::WorkspaceRow(id) => vec![plain_item(
                    pick(zh, "Rename workspace", "重新命名工作區"),
                    UiAction::RenameWorkspace(id),
                )],
                ContextTarget::Workspace => vec![
                    plain_item(pick(zh, "New pane", "新增窗格"), UiAction::NewPane),
                    plain_item(pick(zh, "New tab", "新增分頁"), UiAction::NewTab),
                    MenuItem {
                        checked: model.autofocus != "off",
                        ..plain_item(pick(zh, "AutoFocus", "自動焦點"), UiAction::ToggleAutofocus)
                    },
                    plain_item(
                        pick(zh, "Collapse or expand sidebar", "收合／展開側邊欄"),
                        UiAction::ToggleSidebar,
                    ),
                ],
            };
            if target == ContextTarget::Workspace {
                items.push(MenuItem {
                    separator_before: true,
                    ..plain_item(pick(zh, "Settings…", "設定…"), UiAction::OpenSettings)
                });
            }
            items.into_iter().map(MenuRow::Item).collect()
        }
    }
}

/// Selectable rows of the menu `kind`, in the order `SelectMenuItem(i)` indexes them. Headings
/// are not included; disabled rows are, with `enabled == false`.
pub fn menu_items(kind: MenuKind, model: &ChromeModel) -> Vec<MenuItem> {
    menu_rows(kind, model)
        .into_iter()
        .filter_map(|row| match row {
            MenuRow::Item(item) => Some(item),
            MenuRow::Header(_) => None,
        })
        .collect()
}

fn menu_height(rows: &[MenuRow]) -> f32 {
    let body: f32 = rows
        .iter()
        .map(|row| match row {
            MenuRow::Header(_) => MENU_HEADER_H,
            MenuRow::Item(item) if item.separator_before => MENU_SEP_H + MENU_ROW_H,
            MenuRow::Item(_) => MENU_ROW_H,
        })
        .sum();
    body + 2.0 * MENU_PAD
}

/// Rectangle of the open popup menu: below its anchor (`▾` or `⋯`), right-aligned to the window
/// when it would run past the right edge, and lifted when it would run past the bottom.
/// `None` when no menu is open.
pub fn menu_rect(
    canvas: &mut Canvas<'_>,
    window: [f32; 4],
    model: &ChromeModel,
) -> Option<[f32; 4]> {
    let state = model.menu?;
    let bar = [window[0], window[1], window[2], TITLEBAR_H];
    let slots = bar_slots(canvas, bar, model);
    let anchor = match state.kind {
        MenuKind::NewTab => slots.dropdown,
        MenuKind::Overflow => slots.overflow,
        MenuKind::Context { at: (x, y), .. } => [x, y, 0.0, 0.0],
    };
    let height = menu_height(&menu_rows(state.kind, model));
    let right_limit = window[0] + window[2] - MENU_PAD;
    let x = if anchor[0] + MENU_W > right_limit {
        right_limit - MENU_W
    } else {
        anchor[0]
    };
    let below = anchor[1] + anchor[3] + MENU_GAP;
    let bottom_limit = window[1] + window[3] - MENU_PAD;
    let y = if below + height > bottom_limit {
        (bottom_limit - height).max(bar[1] + TITLEBAR_H)
    } else {
        below
    };
    Some([x.max(window[0]), y, MENU_W, height])
}

/// Open popup menu. A `CloseMenu` backdrop covers everything under the bar, so the bar itself
/// stays clickable. Every enabled row registers `SelectMenuItem(i)`, the same index Enter uses,
/// so hover, click and Enter always pick the same row. Disabled rows are drawn dimmed without
/// a hit.
pub fn menu(canvas: &mut Canvas<'_>, window: [f32; 4], model: &ChromeModel) {
    if model.dialog != Dialog::None {
        return;
    }
    let (Some(state), Some(rect)) = (model.menu, menu_rect(canvas, window, model)) else {
        return;
    };
    let backdrop = [
        window[0],
        window[1] + TITLEBAR_H,
        window[2],
        (window[3] - TITLEBAR_H).max(0.0),
    ];
    canvas.hit(backdrop, UiAction::CloseMenu);
    let c = canvas.theme.colors;
    canvas.panel(rect, c.surface_overlay, c.border, canvas.theme.radii.md);
    canvas.hit(rect, UiAction::Swallow);
    let mut y = rect[1] + MENU_PAD;
    let mut index = 0;
    for row in menu_rows(state.kind, model) {
        match row {
            MenuRow::Header(text) => {
                let r = [
                    rect[0] + MENU_PAD + 8.0,
                    y,
                    rect[2] - 2.0 * MENU_PAD - 16.0,
                    MENU_HEADER_H,
                ];
                canvas.label(r, &text, TextSpec::ui(HEADER_SIZE), c.muted_foreground);
                y += MENU_HEADER_H;
            }
            MenuRow::Item(item) => {
                if item.separator_before {
                    let line = [
                        rect[0] + MENU_PAD + 6.0,
                        y + MENU_SEP_H / 2.0,
                        rect[2] - 2.0 * MENU_PAD - 12.0,
                        1.0,
                    ];
                    canvas.fill(line, c.border, 0.0);
                    y += MENU_SEP_H;
                }
                let r = [rect[0] + MENU_PAD, y, rect[2] - 2.0 * MENU_PAD, MENU_ROW_H];
                draw_menu_row(canvas, r, &item, index == state.selected);
                if item.enabled {
                    canvas.hit(r, UiAction::SelectMenuItem(index));
                }
                index += 1;
                y += MENU_ROW_H;
            }
        }
    }
}

/// One selectable row: highlight on hover or keyboard selection, optional check, label, and the
/// shortcut right-aligned in muted text.
fn draw_menu_row(canvas: &mut Canvas<'_>, r: [f32; 4], item: &MenuItem, selected: bool) {
    let c = canvas.theme.colors;
    let highlighted = item.enabled && (selected || canvas.hovered(r));
    if highlighted {
        canvas.panel(r, c.ghost_hover, c.ghost_hover, canvas.theme.radii.sm);
    }
    let ink = if !item.enabled {
        c.muted_foreground
    } else if item.danger {
        c.danger
    } else {
        c.foreground
    };
    if item.checked {
        let check = [r[0] + 8.0, r[1], 14.0, r[3]];
        let spec = TextSpec {
            face: Face::Symbol,
            ..TextSpec::ui(SMALL_SIZE)
        };
        canvas.label(check, "✓", spec, c.foreground);
    }
    let keys_w = item.shortcut.as_deref().map_or(0.0, |keys| {
        canvas
            .painter
            .measure(keys, TextSpec::ui(TINY_SIZE + 1.0))
            .width
            + 8.0
    });
    let label = [r[0] + 26.0, r[1], (r[2] - 26.0 - keys_w).max(0.0), r[3]];
    canvas.label(label, &item.label, TextSpec::ui(UI_SIZE), ink);
    if let Some(keys) = &item.shortcut {
        let keys_rect = [r[0] + r[2] - keys_w, r[1], keys_w, r[3]];
        let spec = TextSpec::ui(TINY_SIZE + 1.0);
        canvas.label(keys_rect, keys, spec, c.muted_foreground);
    }
}
