use super::*;

#[test]
fn busy_state_ignores_repeated_clicks() {
    let mut dialog = Dialog::Machines(MachinesDialog {
        field: RenameField {
            text: "connection secret".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    assert!(matches!(
        prepare(&mut dialog, Action::Join),
        Some(Request::Join(_))
    ));
    assert!(prepare(&mut dialog, Action::Join).is_none());
    assert!(prepare(&mut dialog, Action::Enable).is_none());
    let mut hub = Dialog::Lan(HubDialog::default());
    assert!(prepare(&mut hub, Action::Status).is_some());
    assert!(prepare(&mut hub, Action::Status).is_none());
    assert!(prepare(&mut hub, Action::Invite).is_none());
}

#[test]
fn late_result_after_close_is_dropped_even_after_reopen() {
    let (tx, rx) = channel();
    let control = RemoteControl::default();
    let mut jobs = Jobs {
        pending: Some(rx),
        control: Some(control.clone()),
        ..Default::default()
    };
    jobs.close();
    assert!(control.is_cancelled());
    assert!(tx.send(Ok(Outcome::Joined)).is_err());
    let mut dialog = Dialog::Machines(MachinesDialog::default());
    assert_eq!(jobs.poll(&mut dialog, false), (false, false));
    assert_eq!(dialog, Dialog::Machines(MachinesDialog::default()));
}

#[test]
fn queued_secret_is_discarded_on_close() {
    let (tx, rx) = channel();
    let status = Status {
        config: crate::net::server::LanConfig::default(),
        fingerprint: None,
        connected: 0,
        devices: Vec::new(),
        pairing_active: true,
    };
    let invite = Invite {
        listen: status.config.listen,
        fingerprint: format!("sha256:{}", "ab".repeat(32)),
        hub_name: "hub".into(),
        code: "012345".into(),
        expires_unix: u64::MAX,
    };
    assert!(
        tx.send(Ok(Outcome::Hub(
            Box::new(status),
            Some(invite),
            String::new(),
        )))
        .is_ok()
    );
    let mut jobs = Jobs {
        pending: Some(rx),
        control: None,
        refreshed: None,
        polling: false,
    };
    jobs.close();
    let mut dialog = Dialog::Lan(HubDialog::default());
    assert_eq!(jobs.poll(&mut dialog, false), (false, false));
    assert_eq!(dialog, Dialog::Lan(HubDialog::default()));
}

#[test]
fn pending_job_rejects_another_start_without_editing_the_field() {
    let (_tx, rx) = channel();
    let mut jobs = Jobs {
        pending: Some(rx),
        control: None,
        refreshed: None,
        polling: false,
    };
    let mut dialog = Dialog::Machines(MachinesDialog {
        field: RenameField {
            text: "connection secret".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    let before = dialog.clone();
    jobs.start(&mut dialog, Action::Join, Remote::default(), false);
    assert_eq!(dialog, before);
    assert!(jobs.pending.is_some());
}

#[test]
fn empty_or_composing_field_does_not_start_pairing() {
    for field in [
        RenameField::default(),
        RenameField {
            text: "  ".into(),
            ..Default::default()
        },
        RenameField {
            text: "connection secret".into(),
            preedit: "輸入".into(),
            ..Default::default()
        },
    ] {
        let mut dialog = Dialog::Machines(MachinesDialog {
            field,
            ..Default::default()
        });
        let before = dialog.clone();
        assert!(prepare(&mut dialog, Action::Join).is_none());
        assert_eq!(dialog, before);
    }
}

#[test]
fn queued_join_success_clears_field_and_refreshes_hubs_only_once() {
    let (tx, rx) = channel();
    assert!(tx.send(Ok(Outcome::Joined)).is_ok());
    let control = RemoteControl::default();
    let mut jobs = Jobs {
        pending: Some(rx),
        control: Some(control.clone()),
        ..Default::default()
    };
    let mut dialog = Dialog::Machines(MachinesDialog {
        field: RenameField {
            text: "connection secret".into(),
            ..Default::default()
        },
        busy: true,
        ..Default::default()
    });
    assert_eq!(jobs.poll(&mut dialog, true), (true, true));
    assert!(control.is_cancelled());
    let Dialog::Machines(state) = &dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.field, RenameField::default());
    assert_eq!(state.message, "連線成功，已儲存機器。");
    assert_eq!(jobs.poll(&mut dialog, true), (false, false));
}

#[test]
fn disconnected_worker_clears_busy_without_refreshing_hubs() {
    let (tx, rx) = channel();
    drop(tx);
    let control = RemoteControl::default();
    let mut jobs = Jobs {
        pending: Some(rx),
        control: Some(control.clone()),
        ..Default::default()
    };
    let mut dialog = Dialog::Machines(MachinesDialog {
        busy: true,
        ..Default::default()
    });
    assert_eq!(jobs.poll(&mut dialog, false), (true, false));
    assert!(control.is_cancelled());
    let Dialog::Machines(state) = dialog else {
        panic!("wrong dialog")
    };
    assert!(!state.busy && state.error);
    assert_eq!(state.message, "The LAN task stopped. Try again.");
}

#[test]
fn successful_join_clears_text_caret_preedit_and_error() {
    let mut dialog = Dialog::Machines(MachinesDialog {
        field: RenameField {
            text: "connection secret".into(),
            caret: 17,
            preedit: "輸入".into(),
            error: "old".into(),
        },
        busy: true,
        error: true,
        message: "old".into(),
    });
    assert!(apply(&mut dialog, Ok(Outcome::Joined), false, false));
    let Dialog::Machines(state) = dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.field, RenameField::default());
    assert!(!state.busy && !state.error);
    assert_eq!(state.message, "Connected. Machine saved.");
}

fn test_status(enabled: bool, pairing_active: bool) -> Status {
    Status {
        config: crate::net::server::LanConfig {
            enabled,
            ..Default::default()
        },
        fingerprint: None,
        connected: 0,
        devices: Vec::new(),
        pairing_active,
    }
}

fn test_invite() -> Invite {
    Invite {
        listen: std::net::SocketAddr::from(([192, 168, 1, 12], 7420)),
        fingerprint: format!("sha256:{}", "ab".repeat(32)),
        hub_name: "hub".into(),
        code: "012345".into(),
        expires_unix: u64::MAX,
    }
}

#[test]
fn disabled_or_unknown_hub_rejects_unavailable_actions() {
    let mut dialog = Dialog::Lan(HubDialog::default());
    assert!(prepare(&mut dialog, Action::Enable).is_none());
    dialog = Dialog::Lan(HubDialog {
        status: Some(test_status(false, false)),
        ..Default::default()
    });
    for action in [
        Action::Disable,
        Action::Invite,
        Action::Copy,
        Action::Join,
        Action::Revoke("missing".into()),
    ] {
        assert!(prepare(&mut dialog, action).is_none());
    }
    #[cfg(windows)]
    assert!(prepare(&mut dialog, Action::Firewall).is_none());
    assert!(matches!(
        prepare(&mut dialog, Action::Enable),
        Some(Request::Hub(Action::Enable))
    ));
    assert!(prepare(&mut dialog, Action::Enable).is_none());
}

#[test]
fn status_update_removes_inactive_or_disabled_invites() {
    for (enabled, active) in [(false, true), (true, false), (true, true)] {
        let mut dialog = Dialog::Lan(HubDialog {
            invite: Some(test_invite()),
            busy: true,
            ..Default::default()
        });
        assert!(!apply(
            &mut dialog,
            Ok(Outcome::Hub(
                Box::new(test_status(enabled, active)),
                None,
                String::new(),
            )),
            false,
            false,
        ));
        let Dialog::Lan(state) = dialog else {
            panic!("wrong dialog")
        };
        assert_eq!(state.invite.is_some(), enabled && active);
        assert!(!state.busy);
    }
}

#[test]
fn expired_invite_is_discarded_before_copy() {
    let mut invite = test_invite();
    invite.expires_unix = 0;
    let mut dialog = Dialog::Lan(HubDialog {
        invite: Some(invite),
        message: "old failure".into(),
        error: true,
        ..Default::default()
    });
    copy_invite(&mut dialog, None, false);
    let Dialog::Lan(state) = dialog else {
        panic!("wrong dialog")
    };
    assert!(state.invite.is_none());
    assert!(state.message.is_empty());
    assert!(!state.error);
}

#[test]
fn malformed_join_is_rejected_without_echoing_the_paste() {
    let text = "lan://hub:7420#123456#sha256:ab";
    for zh in [false, true] {
        let Err(error) = execute(Request::Join(text.into()), &RemoteControl::default(), zh) else {
            panic!("malformed input must fail before local storage or network access")
        };
        assert!(!error.contains("123456"));
        assert!(!error.contains("lan://"));
        let state = MachinesDialog {
            field: RenameField {
                text: text.into(),
                preedit: "123456".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!format!("{state:?}").contains("123456"));
    }
}

#[test]
fn join_errors_never_echo_input_or_peer_text() {
    for text in [
        "secret 123456",
        "TLS failed 123456",
        "authentication 123456",
        "catalog 123456",
    ] {
        for zh in [false, true] {
            assert!(!join_error(&anyhow::anyhow!(text), zh).contains("123456"));
        }
    }
}

#[test]
fn background_poll_keeps_buttons_copy_and_layout_available() {
    let mut dialog = Dialog::Lan(HubDialog {
        status: Some(test_status(true, true)),
        invite: Some(test_invite()),
        ..Default::default()
    });
    let before = dialog.clone();
    assert!(matches!(
        prepare(&mut dialog, Action::Poll),
        Some(Request::Hub(Action::Poll))
    ));
    assert_eq!(dialog, before);
    let Dialog::Lan(state) = &dialog else {
        panic!("wrong dialog")
    };
    let parts = hub_parts(false, state);
    use crate::desktop_acme::{
        canvas::{Canvas, Pointer},
        model::ChromeModel,
        paint::{Fonts, Painter},
        theme,
    };
    let mut scene = acme_core::Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh: false,
        hits: Vec::new(),
    };
    let model = ChromeModel {
        dialog: dialog.clone(),
        ..Default::default()
    };
    crate::desktop_acme::dialogs::dialog(&mut canvas, [0.0, 32.0, 720.0, 408.0], &model);
    assert!(canvas.hits.iter().any(|hit| {
        hit.action == UiAction::Lan(Action::Copy) && hit.rect[2] > 0.0 && hit.rect[3] > 0.0
    }));
    assert!(!parts.iter().any(|part| matches!(
        part, DialogPart::Line(text, _) if text == "Working…"
    )));
    copy_invite(&mut dialog, None, false);
    let Dialog::Lan(state) = &dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.message, "Cannot copy to the clipboard.");
    assert!(prepare(&mut dialog, Action::Invite).is_some());
}

#[test]
fn user_action_supersedes_a_poll_and_drops_its_late_result() {
    let (tx, rx) = channel();
    let control = RemoteControl::default();
    let mut jobs = Jobs {
        pending: Some(rx),
        control: Some(control.clone()),
        refreshed: None,
        polling: true,
    };
    // Malformed pairing exercises admission without accessing disk or the network.
    let mut dialog = Dialog::Machines(MachinesDialog {
        field: RenameField {
            text: "invalid connection string".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    jobs.start(&mut dialog, Action::Join, Remote::default(), false);
    assert!(control.is_cancelled());
    assert!(tx.send(Err("stale poll error".into())).is_err());
    assert!(!jobs.polling);
    assert!(jobs.pending.is_some());
    let Dialog::Machines(state) = &dialog else {
        panic!("wrong dialog")
    };
    assert!(state.busy);
    jobs.close();
}

#[test]
fn successful_poll_preserves_action_error_until_the_next_user_action() {
    let (tx, rx) = channel();
    let mut status = test_status(true, false);
    status.connected = 2;
    assert!(
        tx.send(Ok(Outcome::Hub(
            Box::new(status.clone()),
            None,
            String::new(),
        )))
        .is_ok()
    );
    let control = RemoteControl::default();
    let mut jobs = Jobs {
        pending: Some(rx),
        control: Some(control.clone()),
        refreshed: None,
        polling: true,
    };
    let mut dialog = Dialog::Lan(HubDialog {
        status: Some(test_status(true, true)),
        invite: Some(test_invite()),
        message: "old failure".into(),
        error: true,
        ..Default::default()
    });
    assert_eq!(jobs.poll(&mut dialog, false), (true, false));
    let Dialog::Lan(state) = &dialog else {
        panic!("wrong dialog")
    };
    assert!(!state.busy);
    assert!(state.error);
    assert_eq!(state.message, "old failure");
    assert_eq!(state.status, Some(status));
    assert!(state.invite.is_none());
    assert!(!jobs.polling);
    assert!(jobs.pending.is_none());
    assert!(jobs.refreshed.is_some());
    assert!(control.is_cancelled());
    assert_eq!(jobs.poll(&mut dialog, false), (false, false));
    assert!(matches!(
        prepare(&mut dialog, Action::Status),
        Some(Request::Hub(Action::Status))
    ));
    let Dialog::Lan(state) = dialog else {
        panic!("wrong dialog")
    };
    assert!(state.busy);
    assert!(!state.error);
    assert!(state.message.is_empty());
}

#[test]
fn failed_or_disconnected_poll_preserves_action_messages_and_errors() {
    for disconnected in [false, true] {
        for action_error in [false, true] {
            let (tx, rx) = channel();
            if !disconnected {
                assert!(tx.send(Err("background read failed".into())).is_ok());
            }
            drop(tx);
            let mut jobs = Jobs {
                pending: Some(rx),
                control: None,
                refreshed: None,
                polling: true,
            };
            let mut dialog = Dialog::Lan(HubDialog {
                message: "user action result".into(),
                error: action_error,
                ..Default::default()
            });
            let before = dialog.clone();
            assert_eq!(jobs.poll(&mut dialog, false), (true, false));
            assert_eq!(dialog, before);
            assert!(!jobs.polling);
            assert!(jobs.pending.is_none());
            assert!(jobs.refreshed.is_some());
        }
    }
}

#[test]
fn successful_poll_cannot_replace_an_action_message_even_with_nonempty_text() {
    for action_error in [false, true] {
        let mut dialog = Dialog::Lan(HubDialog {
            message: "user action result".into(),
            error: action_error,
            ..Default::default()
        });
        assert!(!apply(
            &mut dialog,
            Ok(Outcome::Hub(
                Box::new(test_status(true, false)),
                None,
                "background message".into(),
            )),
            false,
            true,
        ));
        let Dialog::Lan(state) = dialog else {
            panic!("wrong dialog")
        };
        assert_eq!(state.message, "user action result");
        assert_eq!(state.error, action_error);
        assert!(!state.busy);
        assert_eq!(state.status, Some(test_status(true, false)));
    }
}

#[test]
fn next_user_action_including_refresh_clears_the_old_error() {
    for action in [Action::Status, Action::Invite, Action::Disable] {
        let mut dialog = Dialog::Lan(HubDialog {
            status: Some(test_status(true, false)),
            message: "old failure".into(),
            error: true,
            ..Default::default()
        });
        assert!(prepare(&mut dialog, action).is_some());
        let Dialog::Lan(state) = dialog else {
            panic!("wrong dialog")
        };
        assert!(state.busy);
        assert!(!state.error);
        assert!(state.message.is_empty());
    }
}

#[test]
fn machine_paste_is_single_line_and_bounded_in_unicode_characters() {
    let field = RenameField::default();
    assert_eq!(
        field.machine_paste("  lan://hu\r\nb:7420\n  "),
        "lan://hub:7420"
    );
    assert_eq!(field.machine_paste("a\u{2028}b\u{2029}c"), "abc");
    let pasted = field.machine_paste(&"區".repeat(10_000));
    assert_eq!(pasted.chars().count(), 600);
    assert_eq!(pasted.len(), 1800);
    let mut field = RenameField {
        text: "區".repeat(599),
        ..Default::default()
    };
    assert_eq!(field.machine_paste("中文"), "中");
    field.text.push('中');
    assert!(field.machine_paste("more").is_empty());
}

#[test]
fn machine_paste_does_not_scan_past_the_bounded_clipboard_prefix() {
    let text = format!("{}suffix must not be scanned", "\n".repeat(100_000));
    assert!(RenameField::default().machine_paste(&text).is_empty());
}

#[test]
fn join_permission_messages_require_a_real_permission_failure() {
    for text in [
        "duplicate machine id or label in catalog",
        "machine label already exists: storage permission catalog",
        "catalog read failed",
        "storage codec failed",
        "permission metadata invalid",
    ] {
        for zh in [false, true] {
            let message = join_error(&anyhow::anyhow!(text), zh);
            assert!(!message.contains("storage permissions"));
            assert!(!message.contains("儲存權限"));
        }
    }
    let error = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        .context("save machine catalog");
    assert!(join_error(&error, false).contains("storage permissions"));
    assert!(join_error(&error, true).contains("儲存權限"));
    for text in [
        "unsafe ACL at a private LAN path",
        "LAN storage permissions: unsafe ACL at a private LAN path",
    ] {
        assert!(join_error(&anyhow::anyhow!(text), false).contains("storage permissions"));
    }
}

#[test]
fn host_does_not_clear_the_lan_shape_cache_on_poll_tick_or_copy() {
    // Structural guard: Painter's cache is private; exercise the host invalidation
    // sites without exposing cache internals or requiring a native window.
    let source = include_str!("host.rs");
    let wake = source
        .split_once("let (lan_changed, refresh_hubs)")
        .expect("LAN poll")
        .1;
    let wake = wake
        .split_once("changed |= lan_changed")
        .expect("repaint")
        .0;
    let compact: String = wake.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        compact.contains("ifrefresh_hubs{self.painter.set_families(Fonts::platform(self.app.zh));")
    );
    assert_eq!(wake.matches("set_families").count(), 1);
    let tick = source
        .split_once("fn background_tick(&mut self)")
        .expect("tick")
        .1;
    let tick = tick.split_once("fn frame(").expect("frame").0;
    assert!(!tick.contains("set_families"));
    let copy = source
        .split_once("UiAction::Lan(lan::Action::Copy) =>")
        .expect("copy")
        .1;
    let copy = copy
        .split_once("UiAction::Lan(action)")
        .expect("other actions")
        .0;
    assert!(!copy.contains("set_families"));
}
