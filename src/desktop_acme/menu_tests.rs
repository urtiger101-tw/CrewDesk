//! Tests for the popup menus in `menu.rs`: row order and labels, selection by index and the
//! anchor rectangle of `menu_rect`.
use super::*;
use crate::desktop_acme::menu::{MENU_GAP, MENU_PAD, MENU_W, MenuRow, menu_rect, menu_rows};
use crate::desktop_acme::model::{ContextTarget, NewTabEntry};

#[test]
fn pane_context_menu_stays_in_window_and_only_copies_its_own_selection() {
    for zh in [false, true] {
        for copy_pane in [None, Some(1), Some(2)] {
            let kind = MenuKind::Context {
                target: ContextTarget::Pane(1),
                at: (715.0, 435.0),
            };
            let model = ChromeModel {
                zh,
                copy_pane,
                agents: vec![AgentModel {
                    pane_id: 1,
                    ..Default::default()
                }],
                menu: Some(MenuState { kind, selected: 1 }),
                ..Default::default()
            };
            let items = menu_items(kind, &model);
            assert_eq!(items[0].enabled, copy_pane == Some(1));
            assert_eq!(
                items.iter().map(|i| i.action.clone()).collect::<Vec<_>>(),
                vec![
                    UiAction::CopyPane(1),
                    UiAction::PastePane(1),
                    UiAction::NewPaneAt(1),
                    UiAction::ClosePane(1)
                ]
            );
            let (scene, hits) = run(zh, |c| {
                let r = menu_rect(c, [0.0, 0.0, 720.0, 440.0], &model).unwrap();
                assert!(r[0] >= 0.0 && r[1] >= TITLEBAR_H);
                assert!(r[0] + r[2] <= 720.0 && r[1] + r[3] <= 440.0);
                menu(c, [0.0, 0.0, 720.0, 440.0], &model);
            });
            assert_eq!(
                actions(&hits).contains(&UiAction::SelectMenuItem(0)),
                copy_pane == Some(1)
            );
            assert!(scene.validate().is_ok());
        }
    }
}

#[test]
fn overflow_menu_lists_actions_in_spec_order_with_bilingual_labels() {
    let model = ChromeModel {
        autofocus: "tabs".into(),
        can_restart_hub: true,
        ..Default::default()
    };
    let items = menu_items(MenuKind::Overflow, &model);
    let en: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        en,
        [
            "New pane",
            "AutoFocus: tabs",
            "Switch language",
            "Hide sidebar",
            "Launch subagent…",
            "Controller…",
            "Settings…",
            "Machines…",
            "About",
            "Restart CrewDesk Hub…",
            "Quit all sessions"
        ]
    );
    let item_actions: Vec<UiAction> = items.iter().map(|i| i.action.clone()).collect();
    assert_eq!(
        item_actions,
        [
            UiAction::NewPane,
            UiAction::ToggleAutofocus,
            UiAction::ToggleLanguage,
            UiAction::SetSidebar(SidebarMode::Hidden),
            UiAction::OpenLaunch,
            UiAction::OpenController,
            UiAction::OpenSettings,
            UiAction::OpenMachines,
            UiAction::OpenAbout,
            UiAction::OpenRestartHub,
            UiAction::OpenQuit,
        ]
    );
    assert!(
        items[1].checked && !items[0].checked,
        "check on AutoFocus when on"
    );
    assert!(items[6].separator_before && items[10].separator_before);
    assert!(items[10].danger && !items[9].danger);
    assert!(items.iter().all(|i| i.enabled));

    let off = ChromeModel {
        zh: true,
        autofocus: "off".into(),
        ..Default::default()
    };
    let items = menu_items(MenuKind::Overflow, &off);
    assert_eq!(items[0].label, "新窗格");
    assert_eq!(items[1].label, "自動焦點：off");
    assert!(!items[1].checked, "off has no check mark");
    assert_eq!(items[9].label, "重啟 CrewDesk Hub…");
    assert!(!items[9].enabled);
    assert_eq!(items[10].label, "結束全部工作階段");
}

#[test]
fn new_tab_menu_groups_by_machine_and_disables_placeholder_agents() {
    let model = ChromeModel {
        new_tab_menu: NewTabMenu::placeholder(),
        ..Default::default()
    };
    let items = menu_items(MenuKind::NewTab, &model);
    assert_eq!(items.len(), 6, "four entries plus Settings and Machines");
    assert_eq!(items[0].label, ">  Default shell");
    assert_eq!(
        items[0].action,
        UiAction::NewTabFrom("local:default".into())
    );
    assert!(items[0].enabled);
    assert!(items[1..4].iter().all(|i| !i.enabled));
    assert_eq!(items[4].action, UiAction::OpenSettings);
    assert_eq!(items[5].action, UiAction::OpenMachines);

    let mut two = NewTabMenu::placeholder();
    two.entries.push(NewTabEntry {
        id: "dev\u{1f}default".into(),
        machine: "devbox".into(),
        machine_is_local: false,
        profile: "Default shell".into(),
        agent: None,
        enabled: false,
    });
    two.entries.push(NewTabEntry {
        id: "local:extra".into(),
        machine: "Local".into(),
        machine_is_local: true,
        profile: "extra".into(),
        agent: None,
        enabled: true,
    });
    let model = ChromeModel {
        new_tab_menu: two,
        ..Default::default()
    };
    let rows = menu_rows(MenuKind::NewTab, &model);
    let headings: Vec<&str> = rows
        .iter()
        .filter_map(|r| match r {
            MenuRow::Header(text) => Some(text.as_str()),
            MenuRow::Item(_) => None,
        })
        .collect();
    assert_eq!(headings, ["Local", "devbox"], "one heading per machine");
    let items = menu_items(MenuKind::NewTab, &model);
    let extra = items.iter().position(|i| i.label == "extra").unwrap();
    let dev = items
        .iter()
        .position(|i| i.label == "Default shell" && !i.enabled)
        .unwrap();
    assert!(extra < dev, "local entries stay under their heading");
}

#[test]
fn new_tab_menu_disabled_rows_register_no_hit() {
    let model = ChromeModel {
        menu: Some(MenuState {
            kind: MenuKind::NewTab,
            selected: 0,
        }),
        new_tab_menu: NewTabMenu::placeholder(),
        ..Default::default()
    };
    let (_, hits) = run(false, |c| menu(c, WINDOW, &model));
    let got = actions(&hits);
    assert_eq!(got[0], UiAction::CloseMenu, "backdrop comes first");
    // Rows are hit by index (row 0 = Default shell, 1..=3 disabled, 4 Settings, 5 Machines).
    assert!(got.contains(&UiAction::SelectMenuItem(0)));
    assert!(got.contains(&UiAction::SelectMenuItem(4)));
    assert!(got.contains(&UiAction::SelectMenuItem(5)));
    assert!(
        !got.iter()
            .any(|a| matches!(a, UiAction::SelectMenuItem(1..=3))),
        "disabled agent rows are not clickable: {got:?}"
    );
    assert!(
        !got.iter().any(|a| matches!(a, UiAction::NewTabFrom(_))),
        "rows never hit their own action directly: {got:?}"
    );
}

#[test]
fn new_tab_menu_rows_hit_by_index_and_resolve_to_their_own_action() {
    let model = ChromeModel {
        menu: Some(MenuState {
            kind: MenuKind::NewTab,
            selected: 0,
        }),
        new_tab_menu: NewTabMenu::placeholder(),
        ..Default::default()
    };
    let items = menu_items(MenuKind::NewTab, &model);
    let (_, hits) = run(false, |c| menu(c, WINDOW, &model));
    for (index, item) in items.iter().enumerate() {
        let hit = hits
            .iter()
            .find(|h| h.action == UiAction::SelectMenuItem(index));
        assert_eq!(
            hit.is_some(),
            item.enabled,
            "row {index} ({}) hit only when enabled",
            item.label
        );
    }
    // Settings is the first footer row after the four entries.
    assert_eq!(items[4].action, UiAction::OpenSettings);
    assert!(hits.iter().any(|h| h.action == UiAction::SelectMenuItem(4)));
}

#[test]
fn overflow_menu_rows_select_by_index_and_backdrop_stays_under_the_bar() {
    let model = ChromeModel {
        menu: Some(MenuState {
            kind: MenuKind::Overflow,
            selected: 0,
        }),
        autofocus: "off".into(),
        ..Default::default()
    };
    let (_, hits) = run(false, |c| menu(c, WINDOW, &model));
    let got = actions(&hits);
    assert!(got.contains(&UiAction::SelectMenuItem(0)));
    assert!(got.contains(&UiAction::SelectMenuItem(6)));
    assert_eq!(hits[0].action, UiAction::CloseMenu);
    assert_eq!(
        hits[0].rect,
        [0.0, TITLEBAR_H, 800.0, 600.0 - TITLEBAR_H],
        "the bar itself is not covered"
    );
    let hidden = ChromeModel {
        dialog: Dialog::About,
        ..model
    };
    let (_, hits) = run(false, |c| menu(c, WINDOW, &hidden));
    assert!(hits.is_empty(), "no menu while a dialog is open");
}

#[test]
fn menu_rect_anchors_below_its_button_and_stays_inside_the_window() {
    let window = [0.0, 0.0, 800.0, 600.0];
    let base = ChromeModel {
        tabs: vec![tab(1, "alpha", true)],
        ..Default::default()
    };
    let (_, bar_hits) = run(false, |c| titlebar(c, [0.0, 0.0, 800.0, 32.0], &base));
    let dropdown = rect_of(&bar_hits, &UiAction::ToggleNewTabMenu);

    let left = ChromeModel {
        menu: Some(MenuState {
            kind: MenuKind::NewTab,
            selected: 0,
        }),
        ..base.clone()
    };
    run(false, |c| {
        let rect = menu_rect(c, window, &left).expect("open menu");
        assert_eq!(rect[0], dropdown[0], "left-aligned to ▾");
        assert_eq!(rect[1], dropdown[1] + dropdown[3] + MENU_GAP);
        assert_eq!(rect[2], MENU_W);
    });

    let right = ChromeModel {
        menu: Some(MenuState {
            kind: MenuKind::Overflow,
            selected: 0,
        }),
        ..base
    };
    run(false, |c| {
        let rect = menu_rect(c, window, &right).expect("open menu");
        assert!(
            rect[0] + rect[2] <= window[2] - MENU_PAD,
            "pulled inside: {rect:?}"
        );
        assert!(rect[1] >= TITLEBAR_H);
    });
    run(false, |c| {
        assert!(menu_rect(c, window, &ChromeModel::default()).is_none())
    });
}

#[test]
fn overflow_menu_offers_hide_or_show_sidebar() {
    for (mode, action, en, zh) in [
        (
            SidebarMode::Expanded,
            SidebarMode::Hidden,
            "Hide sidebar",
            "隱藏側邊欄",
        ),
        (
            SidebarMode::Rail,
            SidebarMode::Hidden,
            "Hide sidebar",
            "隱藏側邊欄",
        ),
        (
            SidebarMode::Hidden,
            SidebarMode::Expanded,
            "Show sidebar",
            "顯示側邊欄",
        ),
    ] {
        for (is_zh, label) in [(false, en), (true, zh)] {
            let model = ChromeModel {
                zh: is_zh,
                sidebar_mode: mode,
                ..Default::default()
            };
            let items = menu_items(MenuKind::Overflow, &model);
            let item = items
                .iter()
                .find(|item| item.action == UiAction::SetSidebar(action))
                .unwrap_or_else(|| panic!("{mode:?} lacks {label}"));
            assert_eq!(item.label, label);
        }
    }
}
