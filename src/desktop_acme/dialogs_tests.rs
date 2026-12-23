//! Tests for the dialogs in `dialogs.rs`: close tab, quit, about, rename, settings and machines.
use super::*;
use crate::desktop_acme::canvas::SMALL_SIZE;
use crate::desktop_acme::dialogs::{
    DIALOG_MARGIN, DIALOG_MAX_W, DIALOG_PAD, DialogPart, Tone, about_parts, card_height,
    dialog_parts, fit_parts, last_tab_lines, scroll_text,
};
use crate::desktop_acme::model::RenameField;
use crate::desktop_acme::paint::TextSpec;

fn close_tab(panes: Option<usize>, is_last: bool) -> Dialog {
    Dialog::CloseTab {
        tab_id: 7,
        title: "alpha".into(),
        panes,
        is_last,
    }
}

/// Text of the danger-toned lines, in order.
#[test]
fn about_scrolls_to_every_shortcut_in_a_short_window() {
    for zh in [false, true] {
        let drawn = |height: f32, dialog_scroll: f32| {
            let model = ChromeModel {
                dialog: Dialog::About,
                dialog_scroll,
                ..Default::default()
            };
            let (scene, hits) = run(zh, |c| {
                dialog(c, [0.0, 0.0, 900.0, height], &model);
            });
            let texts = scene
                .commands()
                .iter()
                .filter(|cmd| matches!(cmd, DrawCommand::Text(_)))
                .count();
            (texts, hits)
        };
        let (all, _) = drawn(2_000.0, 0.0);
        let (short, hits) = drawn(400.0, 0.0);
        assert_eq!(short, all, "no line is dropped, zh={zh}");
        let close = hits.last().unwrap();
        assert_eq!(close.action, UiAction::CloseDialog);
        assert!(close.rect[1] + close.rect[3] <= 400.0);
        let mut offset = 0.0;
        assert!(scroll_text(
            &Dialog::About,
            &mut offset,
            440.0,
            -10_000.0,
            zh
        ));
        assert!(offset > 0.0);
        assert!(
            !scroll_text(&Dialog::About, &mut offset, 440.0, -10.0, zh),
            "at the end"
        );
    }
}

#[test]
fn the_focused_button_is_outlined() {
    let outlines = |dialog_focus: Option<UiAction>| {
        let model = ChromeModel {
            dialog: Dialog::Quit,
            dialog_focus,
            ..Default::default()
        };
        let (scene, hits) = run(false, |c| {
            dialog(c, [0.0, 0.0, 900.0, 700.0], &model);
        });
        let quit = hits
            .iter()
            .find(|hit| hit.action == UiAction::QuitAll)
            .unwrap()
            .rect;
        scene
            .commands()
            .iter()
            .filter(|cmd| {
                matches!(cmd, DrawCommand::Quad(q)
                    if q.rect.origin.x.get() == quit[0] - 2.0
                        && q.rect.size.width.get() == quit[2] + 4.0)
            })
            .count()
    };
    assert_eq!(outlines(None), 0);
    assert_eq!(outlines(Some(UiAction::CloseDialog)), 0);
    assert_eq!(outlines(Some(UiAction::QuitAll)), 1);
}

#[test]
fn dialog_errors_wrap_instead_of_being_cut() {
    for error in [
        "the daemon refused the new name because another tab already uses it, try a different one",
        "無法重新命名分頁因為常駐程式拒絕了這個名稱請換一個再試一次並確認沒有重複的名稱存在於工作區",
    ] {
        let dialog = Dialog::Rename(RenameField {
            error: error.into(),
            ..Default::default()
        });
        let lines: Vec<String> = dialog_parts(false, &dialog)
            .into_iter()
            .filter_map(|part| match part {
                DialogPart::Line(line, Tone::Danger) => Some(line),
                _ => None,
            })
            .collect();
        assert!(lines.len() > 1, "{lines:?}");
        for line in &lines {
            let columns: usize = line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            assert!(columns <= 52, "{line}");
        }
        let joined = lines.join(" ");
        let squash = |text: &str| text.split_whitespace().collect::<String>();
        assert_eq!(squash(&joined), squash(error));
    }
}

fn danger_lines(parts: &[DialogPart]) -> Vec<&str> {
    parts
        .iter()
        .filter_map(|part| match part {
            DialogPart::Line(text, Tone::Danger) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn close_tab_dialog_shows_the_pane_count_only_when_the_frame_knows_it() {
    let known = dialog_parts(false, &close_tab(Some(3), false));
    assert!(known.contains(&DialogPart::Line("Panes: 3".into(), Tone::Muted)));
    let zh = dialog_parts(true, &close_tab(Some(3), false));
    assert!(zh.contains(&DialogPart::Line("窗格數：3".into(), Tone::Muted)));
    let unknown = dialog_parts(false, &close_tab(None, false));
    assert!(
        !unknown
            .iter()
            .any(|p| matches!(p, DialogPart::Line(t, _) if t.starts_with("Panes"))),
        "no count line when unknown"
    );
}

#[test]
fn last_tab_dialog_warns_that_the_service_stops_and_sessions_clear() {
    let en = dialog_parts(false, &close_tab(None, true));
    let warning = danger_lines(&en).join(" ");
    assert!(warning.contains("last tab"), "{warning}");
    assert!(warning.contains("background service"), "{warning}");
    assert!(warning.contains("saved sessions"), "{warning}");
    let zh = dialog_parts(true, &close_tab(None, true));
    let warning = danger_lines(&zh).join(" ");
    assert!(warning.contains("最後一個分頁"), "{warning}");
    assert!(warning.contains("背景服務"), "{warning}");
    assert!(warning.contains("已保存的工作階段"), "{warning}");
}

#[test]
fn ordinary_close_tab_dialog_has_no_last_tab_warning() {
    for zh in [false, true] {
        let parts = dialog_parts(zh, &close_tab(Some(2), false));
        assert!(danger_lines(&parts).is_empty(), "zh={zh}");
    }
}

#[test]
fn last_tab_warning_lines_fit_the_card_in_both_languages() {
    let inner = DIALOG_MAX_W - 2.0 * DIALOG_PAD;
    for zh in [false, true] {
        run(zh, |c| {
            for line in last_tab_lines(zh) {
                let width = c.painter.measure(line, TextSpec::ui(SMALL_SIZE)).width;
                assert!(
                    width <= inner,
                    "{line:?} is {width} px, card inner is {inner}"
                );
            }
        });
    }
}

#[test]
fn last_tab_warning_survives_the_smallest_window() {
    let parts = dialog_parts(false, &close_tab(Some(12), true));
    let fitted = fit_parts(parts.clone(), 440.0 - 2.0 * DIALOG_MARGIN);
    assert_eq!(danger_lines(&fitted).len(), danger_lines(&parts).len());
    assert!(matches!(fitted.last(), Some(DialogPart::Buttons(_))));
}

#[test]
fn close_tab_dialog_confirms_the_tab_and_cancels() {
    let model = ChromeModel {
        dialog: close_tab(Some(1), false),
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| assert!(dialog(c, WINDOW, &model).is_none()));
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog,
            UiAction::ConfirmCloseTab(7)
        ]
    );
    assert!(scene.validate().is_ok());
    let zh = dialog_parts(true, &model.dialog);
    assert_eq!(
        zh[0],
        DialogPart::Line("關閉分頁「alpha」？".into(), Tone::Title)
    );
    let en = dialog_parts(false, &model.dialog);
    assert_eq!(
        en[0],
        DialogPart::Line("Close tab \"alpha\"?".into(), Tone::Title)
    );
}

#[test]
fn quit_dialog_registers_cancel_then_quit_all() {
    let model = ChromeModel {
        dialog: Dialog::Quit,
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| assert!(dialog(c, WINDOW, &model).is_none()));
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog,
            UiAction::QuitAll
        ]
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn about_dialog_registers_close_after_the_card() {
    let model = ChromeModel {
        dialog: Dialog::About,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        dialog(c, WINDOW, &model);
    });
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog
        ]
    );
}

#[test]
fn rename_dialog_returns_an_ime_rect_inside_the_card() {
    let field = RenameField {
        text: "分頁一".into(),
        caret: 1,
        preedit: "ni".into(),
        error: "name taken".into(),
    };
    let model = ChromeModel {
        dialog: Dialog::Rename(field),
        ..Default::default()
    };
    let (_, hits) = run(true, |c| {
        let caret = dialog(c, WINDOW, &model).expect("rename returns a caret");
        let card = c.hits[1].rect;
        assert!(
            contains(card, (caret[0], caret[1])),
            "caret {caret:?} outside {card:?}"
        );
        assert!(caret[0] + caret[2] <= card[0] + card[2]);
    });
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog,
            UiAction::SubmitRename
        ]
    );
}

#[test]
fn rename_caret_counts_chars_not_bytes() {
    let at = |caret: usize| {
        let field = RenameField {
            text: "分頁".into(),
            caret,
            ..Default::default()
        };
        let model = ChromeModel {
            dialog: Dialog::Rename(field),
            ..Default::default()
        };
        let mut x = 0.0;
        run(true, |c| x = dialog(c, WINDOW, &model).expect("caret")[0]);
        x
    };
    let (x0, x1, x2, x9) = (at(0), at(1), at(2), at(9));
    assert!(x0 < x1 && x1 < x2, "{x0} {x1} {x2}");
    assert_eq!(x2, x9, "caret past the end clamps to the text length");
}

#[test]
fn rename_error_is_drawn_in_danger_colour() {
    let field = RenameField {
        text: "x".into(),
        error: "taken".into(),
        ..Default::default()
    };
    let model = ChromeModel {
        dialog: Dialog::Rename(field),
        ..Default::default()
    };
    let (scene, _) = run(false, |c| {
        dialog(c, WINDOW, &model);
    });
    let danger: Color = theme::to_color(theme::theme().colors.danger);
    let found = scene
        .commands()
        .iter()
        .any(|cmd| matches!(cmd, DrawCommand::Text(t) if t.color == danger));
    assert!(found, "error text in danger colour");
}

#[test]
fn dialog_none_draws_nothing() {
    let model = ChromeModel::default();
    let (scene, hits) = run(false, |c| assert!(dialog(c, WINDOW, &model).is_none()));
    assert!(scene.commands().is_empty());
    assert!(hits.is_empty());
}

#[test]
fn dialog_labels_follow_the_language() {
    let quit = dialog_parts(true, &Dialog::Quit);
    assert_eq!(
        quit[0],
        DialogPart::Line("結束全部工作階段？".into(), Tone::Title)
    );
    assert_eq!(
        quit[1],
        DialogPart::Line("這會停止常駐程式和所有窗格。".into(), Tone::Body)
    );
    let about = dialog_parts(true, &Dialog::About);
    assert_eq!(
        about[0],
        DialogPart::Line("關於 CrewDesk".into(), Tone::Title)
    );
    let rename = dialog_parts(false, &Dialog::Rename(RenameField::default()));
    assert_eq!(
        rename[0],
        DialogPart::Line("Rename tab".into(), Tone::Title)
    );
}

#[test]
fn about_dialog_fits_the_smallest_window_and_keeps_its_button() {
    for zh in [false, true] {
        let parts = fit_parts(about_parts(zh), 440.0 - 2.0 * DIALOG_MARGIN);
        assert!(card_height(&parts) <= 440.0 - 2.0 * DIALOG_MARGIN);
        assert!(matches!(parts.last(), Some(DialogPart::Buttons(_))));
    }
    let full = about_parts(false);
    assert_eq!(
        fit_parts(full.clone(), 10_000.0).len(),
        full.len(),
        "room for all"
    );
}

#[test]
fn settings_dialog_routes_existing_typed_actions_and_fits_smallest_window() {
    for zh in [false, true] {
        let model = ChromeModel {
            dialog: Dialog::Settings,
            ..Default::default()
        };
        let window = [0.0, 0.0, 720.0, 440.0];
        let (scene, hits) = run(zh, |c| {
            assert!(dialog(c, window, &model).is_none());
        });
        let card = rect_of(&hits, &UiAction::Swallow);
        assert!(fits(card, window));
        for action in [
            UiAction::ToggleLanguage,
            UiAction::FontZoom(-1),
            UiAction::FontZoom(0),
            UiAction::FontZoom(1),
            UiAction::ToggleSnap,
            UiAction::OpenLan,
        ] {
            let button = rect_of(&hits, &action);
            assert!(fits(button, card));
            assert_eq!(
                crate::desktop_acme::canvas::hit_at(&hits, center(button))
                    .unwrap()
                    .action,
                action
            );
        }
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn machines_dialog_has_a_paste_field_connect_and_one_ssh_hint() {
    for zh in [false, true] {
        let model = ChromeModel {
            dialog: Dialog::Machines(Default::default()),
            ..Default::default()
        };
        let parts = dialog_parts(zh, &model.dialog);
        assert!(
            parts
                .iter()
                .any(|part| matches!(part, DialogPart::Field(_)))
        );
        let hints: Vec<_> = parts
            .iter()
            .filter_map(|part| match part {
                DialogPart::Line(line, _) if line.contains("SSH") => Some(line),
                _ => None,
            })
            .collect();
        assert_eq!(hints.len(), 1);
        assert!(hints[0].contains("crewdesk-hub machine add HOST"));
        assert!(!parts.iter().any(
            |part| matches!(part, DialogPart::Line(line, _) if line.contains("crewdesk-cli"))
        ));
        let window = [0.0, 0.0, 720.0, 440.0];
        let (scene, hits) = run(zh, |c| {
            let caret = dialog(c, window, &model).expect("LAN paste field has an IME caret");
            assert!(fits(caret, window));
        });
        assert!(fits(rect_of(&hits, &UiAction::Swallow), window));
        assert_eq!(
            actions(&hits),
            [
                UiAction::CloseDialog,
                UiAction::Swallow,
                UiAction::CloseDialog,
                UiAction::Lan(crate::desktop_acme::lan::Action::Join),
            ]
        );
        assert!(scene.validate().is_ok());
    }
}

fn lan_state(enabled: bool, devices: usize) -> crate::desktop_acme::lan::HubDialog {
    use crate::net::setup::{Device, Status};
    crate::desktop_acme::lan::HubDialog {
        status: Some(Status {
            config: crate::net::server::LanConfig {
                enabled,
                listen: std::net::SocketAddr::from(([192, 168, 1, 12], 7420)),
                allow_cidrs: vec!["192.168.1.0/24".into()],
                ..Default::default()
            },
            fingerprint: None,
            connected: 3,
            devices: (0..devices)
                .map(|i| Device {
                    device_id: format!("device-{i}"),
                    name: format!("PC {i}"),
                    created: 0,
                    last_seen: 0,
                    last_ip: "192.168.1.2".into(),
                })
                .collect(),
            pairing_active: true,
        }),
        ..Default::default()
    }
}

#[test]
fn lan_off_dialog_warns_and_offers_enable_in_both_languages() {
    use crate::desktop_acme::lan::Action;
    for zh in [false, true] {
        let model = ChromeModel {
            dialog: Dialog::Lan(lan_state(false, 0)),
            ..Default::default()
        };
        let parts = dialog_parts(zh, &model.dialog);
        assert_eq!(danger_lines(&parts).len(), 1);
        assert!(danger_lines(&parts)[0].contains(if zh { "執行命令" } else { "run commands" }));
        let (scene, hits) = run(zh, |c| {
            dialog(c, [0.0, 0.0, 720.0, 440.0], &model);
        });
        assert!(actions(&hits).contains(&UiAction::Lan(Action::Enable)));
        assert!(!actions(&hits).contains(&UiAction::Lan(Action::Invite)));
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn lan_on_dialog_has_address_count_invite_disable_and_at_most_five_devices() {
    use crate::desktop_acme::lan::Action;
    for zh in [false, true] {
        let model = ChromeModel {
            dialog: Dialog::Lan(lan_state(true, 8)),
            ..Default::default()
        };
        let parts = dialog_parts(zh, &model.dialog);
        assert!(parts.iter().any(|p| matches!(
            p,
            DialogPart::Line(text, _)
                if text.contains("192.168.1.12:7420") && text.ends_with('3')
        )));
        assert_eq!(
            parts
                .iter()
                .filter(|p| matches!(p, DialogPart::Device(..)))
                .count(),
            5
        );
        let (scene, hits) = run(zh, |c| {
            dialog(c, WINDOW, &model);
        });
        let actions = actions(&hits);
        for action in [
            Action::Invite,
            Action::Disable,
            Action::Revoke("device-0".into()),
        ] {
            assert!(actions.contains(&UiAction::Lan(action)));
        }
        #[cfg(windows)]
        assert!(actions.contains(&UiAction::Lan(Action::Firewall)));
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn lan_invite_keeps_full_fingerprint_and_close_visible_while_scrolling() {
    use crate::desktop_acme::lan::Action;
    let mut state = lan_state(true, 5);
    state.invite = Some(crate::net::setup::Invite {
        listen: std::net::SocketAddr::from(([192, 168, 1, 12], 7420)),
        fingerprint: format!("sha256:{}", "ab".repeat(32)),
        code: "012345".into(),
        hub_name: "hub".into(),
        expires_unix: u64::MAX,
    });
    let mut model = ChromeModel {
        dialog: Dialog::Lan(state),
        ..Default::default()
    };
    let parts = dialog_parts(false, &model.dialog);
    let invite = parts
        .iter()
        .find_map(|p| match p {
            DialogPart::Invite(i) => Some(i),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        crate::net::setup::parse_invite(&invite.connection_string())
            .unwrap()
            .fingerprint,
        invite.fingerprint
    );
    assert!(
        danger_lines(&parts)
            .iter()
            .any(|line| line.contains("5 minutes") && line.contains("full access"))
    );
    let window_height = 440.0;
    let title_h = crate::desktop_acme::chrome::TITLEBAR_H;
    let window = [0.0, title_h, 720.0, window_height - title_h];
    for delta in [0.0, -10_000.0] {
        crate::desktop_acme::dialogs::scroll_lan(&mut model.dialog, window_height, delta, false);
        let (scene, hits) = run(false, |c| {
            dialog(c, window, &model);
        });
        let card = rect_of(&hits, &UiAction::Swallow);
        assert!(fits(card, window));
        let close = hits
            .iter()
            .rev()
            .find(|h| h.action == UiAction::CloseDialog)
            .unwrap();
        assert!(fits(close.rect, card));
        for hit in hits
            .iter()
            .filter(|h| matches!(&h.action, UiAction::Lan(_)) && h.rect[2] > 0.0 && h.rect[3] > 0.0)
        {
            assert!(fits(hit.rect, card));
        }
        if delta == 0.0 {
            let copy = rect_of(&hits, &UiAction::Lan(Action::Copy));
            assert!(copy[2] > 0.0 && copy[3] > 0.0);
        } else {
            let revoke = rect_of(&hits, &UiAction::Lan(Action::Revoke("device-4".into())));
            assert!(revoke[2] > 0.0);
            assert_eq!(revoke[3], crate::desktop_acme::chrome::CONTROL_H);
            let Dialog::Lan(state) = &model.dialog else {
                panic!("wrong dialog")
            };
            let expected = card_height(&parts) - (window[3] - 2.0 * DIALOG_MARGIN);
            assert_eq!(state.scroll, expected.max(0.0));
        }
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn restart_dialog_warns_and_all_lines_fit_the_card() {
    let dialog = Dialog::RestartHub {
        expected_epoch: "e1".into(),
    };
    for zh in [false, true] {
        let parts = dialog_parts(zh, &dialog);
        let lines: Vec<&str> = parts
            .iter()
            .filter_map(|part| match part {
                DialogPart::Line(text, _) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let text = lines.join(" ");
        for phrase in if zh {
            ["執行程序", "終端輸入", "持久化", "視窗"]
        } else {
            ["processes", "terminal input", "persistence", "window"]
        } {
            assert!(text.contains(phrase), "missing {phrase}: {text}");
        }
        run(zh, |canvas| {
            for part in &parts {
                if let DialogPart::Line(line, tone) = part {
                    let spec = match tone {
                        Tone::Title => TextSpec::ui(crate::desktop_acme::chrome::BRAND_SIZE).bold(),
                        Tone::Body => TextSpec::ui(crate::desktop_acme::canvas::UI_SIZE),
                        Tone::Muted | Tone::Danger => TextSpec::ui(SMALL_SIZE),
                    };
                    let width = canvas.painter.measure(line, spec).width;
                    assert!(
                        width <= DIALOG_MAX_W - 2.0 * DIALOG_PAD,
                        "{line:?}: {width}"
                    );
                }
            }
        });
        let fitted = fit_parts(parts.clone(), 440.0 - 2.0 * DIALOG_MARGIN);
        assert_eq!(fitted, parts);
    }
}
