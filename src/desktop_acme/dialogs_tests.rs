//! Tests for the dialogs in `dialogs.rs`: close tab, quit, about, rename, settings and machines.
use super::*;
use crate::desktop_acme::canvas::SMALL_SIZE;
use crate::desktop_acme::dialogs::{
    DIALOG_MARGIN, DIALOG_MAX_W, DIALOG_PAD, DialogPart, Tone, about_parts, card_height,
    dialog_parts, fit_parts, last_tab_lines,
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
fn machines_dialog_gives_existing_cli_workflow_without_executing_it() {
    for zh in [false, true] {
        let parts = dialog_parts(zh, &Dialog::Machines);
        for command in [
            "crewdesk-cli machine add HOST",
            "crewdesk-cli machine list",
            "crewdesk-cli federation",
        ] {
            assert!(
                parts
                    .iter()
                    .any(|part| matches!(part, DialogPart::Line(line, _) if line == command))
            );
        }
        let model = ChromeModel {
            dialog: Dialog::Machines,
            ..Default::default()
        };
        let window = [0.0, 0.0, 720.0, 440.0];
        let (scene, hits) = run(zh, |c| {
            dialog(c, window, &model);
        });
        assert!(fits(rect_of(&hits, &UiAction::Swallow), window));
        assert_eq!(
            actions(&hits),
            [
                UiAction::CloseDialog,
                UiAction::Swallow,
                UiAction::CloseDialog
            ]
        );
        assert!(scene.validate().is_ok());
    }
}
