//! Keyboard routing of the desktop host: named keys, terminal keys and dialog keys.
use super::*;

impl Host {
    // ── Keyboard ────────────────────────────────────────────────────────────────────

    pub(super) fn named(key: PlatformKey) -> Option<TerminalKey> {
        Some(match key {
            PlatformKey::Tab => TerminalKey::Tab,
            PlatformKey::Enter => TerminalKey::Enter,
            PlatformKey::Escape => TerminalKey::Escape,
            PlatformKey::ArrowLeft => TerminalKey::Left,
            PlatformKey::ArrowRight => TerminalKey::Right,
            PlatformKey::ArrowUp => TerminalKey::Up,
            PlatformKey::ArrowDown => TerminalKey::Down,
            PlatformKey::PageUp => TerminalKey::PageUp,
            PlatformKey::PageDown => TerminalKey::PageDown,
            PlatformKey::Insert => TerminalKey::Insert,
            PlatformKey::Backspace => TerminalKey::Backspace,
            PlatformKey::Delete => TerminalKey::Delete,
            PlatformKey::Home => TerminalKey::Home,
            PlatformKey::End => TerminalKey::End,
            PlatformKey::Function(n) => TerminalKey::Function(n),
            PlatformKey::Space | PlatformKey::Other => return None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn terminal_key(
        &mut self,
        key: PlatformKey,
        text: Option<&str>,
        character: Option<&str>,
        (ctrl, alt, shift): (bool, bool, bool),
        repeat: bool,
    ) -> bool {
        let before = self.app.visual_state();
        self.forward_key(key, text, character, (ctrl, alt, shift), repeat);
        self.app.visual_state() != before
    }

    /// Send one key to the active pane. Returns nothing; [`Self::terminal_key`] reports
    /// whether the local view changed.
    fn forward_key(
        &mut self,
        key: PlatformKey,
        text: Option<&str>,
        character: Option<&str>,
        (ctrl, alt, shift): (bool, bool, bool),
        repeat: bool,
    ) {
        if let Some(named) = Self::named(key) {
            self.app
                .key(KeyInput::Named(named), ctrl, alt, shift, repeat);
            return;
        }
        if ctrl || alt {
            // Ctrl turns the key text into a control character; the chord needs the letter.
            if let Some(c) = character.or(text) {
                let c = if key == PlatformKey::Space { " " } else { c };
                self.app.key(KeyInput::Text(c), ctrl, alt, shift, repeat);
            }
            return;
        }
        // winit can drop `text` when another key message is queued ahead of WM_CHAR;
        // `character` still names the key, so the typed character is not lost.
        let space = (key == PlatformKey::Space && self.preedit.is_empty()).then_some(" ");
        if let Some(text) = super::super::input::fallback_text(text, character.or(space), shift) {
            self.app.text(&text);
        }
    }

    /// A key while an agent-session card's prompt field has focus.
    pub(super) fn card_key(
        &mut self,
        key: PlatformKey,
        text: Option<&str>,
        character: Option<&str>,
        ctrl: bool,
    ) {
        match key {
            PlatformKey::Escape => {
                self.agent_cards.blur();
            }
            PlatformKey::Enter => {
                self.agent_cards.submit_prompt();
                self.flush_agent_cards();
            }
            _ => {
                let space = (key == PlatformKey::Space).then_some(" ");
                let typed = if ctrl {
                    None
                } else {
                    text.or(character).or(space)
                };
                if let Some(field) = self.agent_cards.field_mut() {
                    rename_key(field, key, typed);
                }
            }
        }
    }

    pub(super) fn dialog_key(
        &mut self,
        key: PlatformKey,
        text: Option<&str>,
        character: Option<&str>,
        ctrl: bool,
    ) {
        let paste = ctrl && character.is_some_and(|c| c.eq_ignore_ascii_case("v"));
        if paste {
            // Read off the UI thread; `clipboard_text_ready` inserts the text.
            self.paste_into_dialog();
            return;
        }
        if key == PlatformKey::Escape {
            self.run_action(UiAction::CloseDialog);
            return;
        }
        match &mut self.dialog {
            Dialog::Rename(field) => {
                if key == PlatformKey::Enter {
                    self.submit_rename();
                } else {
                    rename_key(field, key, if ctrl { None } else { text });
                }
            }
            Dialog::Machines(state) if !state.busy => {
                if key == PlatformKey::Enter {
                    self.run_action(UiAction::Lan(lan::Action::Join));
                } else {
                    rename_key(&mut state.field, key, if ctrl { None } else { text });
                }
            }
            Dialog::Launch(state) => {
                if key == PlatformKey::Enter {
                    self.run_action(UiAction::SubmitLaunch);
                } else {
                    rename_key(&mut state.field, key, if ctrl { None } else { text });
                }
            }
            Dialog::Controller(panel)
                if panel.editing()
                    && !matches!(key, PlatformKey::PageUp | PlatformKey::PageDown) =>
            {
                if key == PlatformKey::Tab {
                    panel.next_field();
                } else {
                    rename_key(panel.field_mut(), key, if ctrl { None } else { text });
                }
            }
            Dialog::Lan(_) | Dialog::Controller(_) => {
                let delta = match key {
                    PlatformKey::ArrowUp => 32.0,
                    PlatformKey::ArrowDown => -32.0,
                    PlatformKey::PageUp => 200.0,
                    PlatformKey::PageDown => -200.0,
                    PlatformKey::Home => f32::MAX,
                    PlatformKey::End => -f32::MAX,
                    _ => 0.0,
                };
                super::super::dialogs::scroll_lan(
                    &mut self.dialog,
                    self.size.1,
                    delta,
                    self.app.zh,
                );
            }
            Dialog::Quit if key == PlatformKey::Enter => self.run_action(UiAction::QuitAll),
            Dialog::RestartHub { .. } if key == PlatformKey::Enter => {
                self.run_action(UiAction::ConfirmRestartHub);
            }
            Dialog::About | Dialog::Settings if key == PlatformKey::Enter => {
                self.run_action(UiAction::CloseDialog);
            }
            Dialog::ClosePane { .. } | Dialog::CloseTab { .. } if key == PlatformKey::Enter => {
                self.run_action(UiAction::CloseDialog);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_acme::selection::Selection;
    use crate::desktop_model::DesktopBackend;

    #[derive(Default)]
    struct Null(std::sync::Arc<std::sync::Mutex<Option<crate::desktop_model::GuiState>>>);

    impl DesktopBackend for Null {
        fn poll(&mut self) -> Option<crate::desktop_model::GuiState> {
            self.0.lock().unwrap().take()
        }
        fn send(&mut self, _: crate::desktop_model::GuiAction) -> Result<(), String> {
            Ok(())
        }
    }

    fn host() -> Host {
        host_with(Null::default())
    }

    fn host_with(backend: Null) -> Host {
        let mut app = App::new(Box::new(backend), false);
        app.state.frame = Some(std::sync::Arc::new(
            super::super::super::snapshot::sample_frame(),
        ));
        Host::new(app, Remote::default(), WindowConfig::default())
    }

    fn press(host: &mut Host, key: PlatformKey) -> bool {
        press_with(host, key, false, None)
    }

    fn press_with(host: &mut Host, key: PlatformKey, ctrl: bool, character: Option<&str>) -> bool {
        host.event(PlatformEvent::Key {
            window: WindowId(1),
            key,
            pressed: true,
            shift: false,
            ctrl,
            alt: false,
            meta: false,
            repeat: false,
            text: None,
            character: character.map(str::to_owned),
        })
    }

    fn pending_host() -> Host {
        use crewdesk_proto::agent_session::{
            OptionKind, OptionView, PermissionView, SessionState, SessionView, Snapshot,
        };
        let mut host = host();
        let session = SessionView {
            id: "s1".into(),
            provider: "claude".into(),
            title: None,
            pane_id: Some(1),
            cwd: "C:/w".into(),
            state: SessionState::Blocked,
            session_id: None,
            model: None,
            enforces_read_only: true,
            approval: "ask".into(),
            can_steer: false,
            can_interrupt: true,
            entries: vec![],
            truncated: false,
            pending: vec![PermissionView {
                request_id: "r1".into(),
                tool: "Bash".into(),
                summary: "ls".into(),
                detail: "ls".into(),
                options: vec![OptionView {
                    id: "a".into(),
                    label: "Allow".into(),
                    kind: OptionKind::AllowOnce,
                }],
            }],
            usage: None,
            last_error: None,
        };
        host.app.state.active_hub = "local".into();
        host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
        host.app.state.agent_sessions = Some(std::sync::Arc::new(Snapshot {
            daemon_epoch: "e".into(),
            revision: 1,
            sessions: vec![session],
        }));
        // Seen long enough ago that its buttons are armed.
        let long_ago = Instant::now()
            .checked_sub(Duration::from_secs(5))
            .unwrap_or_else(Instant::now);
        host.agent_cards.sync(&host.app.state, long_ago);
        host.agent_cards
            .track(&[(1, [0.0, 0.0, 900.0, 700.0])], Some(1), long_ago);
        host
    }

    static SENT: std::sync::Mutex<Vec<crate::agent_session::Request>> =
        std::sync::Mutex::new(Vec::new());

    fn record(request: crate::agent_session::Request) -> Result<(), String> {
        SENT.lock().unwrap().push(request);
        Ok(())
    }

    #[test]
    fn no_key_answers_a_permission_request() {
        let mut host = pending_host();
        host.agent_cards.transport = |_| panic!("a key must never reach the hub");
        for key in [
            PlatformKey::Enter,
            PlatformKey::Space,
            PlatformKey::Tab,
            PlatformKey::Escape,
            PlatformKey::ArrowDown,
        ] {
            press(&mut host, key);
            assert!(
                host.agent_cards.take_outbox().is_empty(),
                "{key:?} queued a request"
            );
        }
        assert!(!host.agent_cards.typing());
    }

    #[test]
    fn the_prompt_field_takes_keys_sends_on_enter_and_leaves_on_escape() {
        let mut host = pending_host();
        host.agent_cards.transport = record;
        host.agent_cards.focus("s1");
        assert!(host.agent_cards.typing());
        for ch in ["h", "i"] {
            host.event(PlatformEvent::Key {
                window: WindowId(1),
                key: PlatformKey::Other,
                pressed: true,
                shift: false,
                ctrl: false,
                alt: false,
                meta: false,
                repeat: false,
                text: Some(ch.into()),
                character: Some(ch.into()),
            });
        }
        press(&mut host, PlatformKey::Space);
        assert_eq!(host.agent_cards.field_mut().unwrap().text, "hi ");
        // Enter and Space neither answer the request nor leave the field.
        assert!(host.agent_cards.typing());
        press(&mut host, PlatformKey::Enter);
        let started = Instant::now();
        loop {
            let sent = SENT.lock().unwrap().clone();
            if let Some(request) = sent.first() {
                assert_eq!(
                    *request,
                    crate::agent_session::Request::Prompt {
                        session: "s1".into(),
                        text: "hi".into(),
                        epoch: Some("e".into()),
                    }
                );
                assert_eq!(sent.len(), 1, "only the prompt, never a respond");
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "prompt not sent"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        press(&mut host, PlatformKey::Escape);
        assert!(!host.agent_cards.typing(), "Esc leaves the field");
    }

    #[test]
    fn a_dialog_or_a_press_elsewhere_takes_the_keyboard_from_the_prompt() {
        let mut host = pending_host();
        host.agent_cards.focus("s1");
        host.set_dialog(crate::desktop_acme::model::Dialog::About);
        assert!(!host.agent_cards.typing());
    }

    #[test]
    fn a_plain_terminal_key_waits_for_the_echo_frame_to_repaint() {
        let mut host = host();
        // The first key starts the blink phase, which is visible.
        assert!(press(&mut host, PlatformKey::ArrowUp));
        assert!(host.app.blink.on());
        assert!(
            !press(&mut host, PlatformKey::ArrowUp),
            "nothing visible changed"
        );
        assert!(!press(&mut host, PlatformKey::ArrowDown));
    }

    #[test]
    fn a_key_that_clears_the_selection_repaints() {
        let mut host = host();
        press(&mut host, PlatformKey::ArrowUp);
        host.app.selection = Some(Selection::start(1, (0, 0)));
        assert!(press(&mut host, PlatformKey::ArrowUp));
        assert!(host.app.selection.is_none());
        assert!(!press(&mut host, PlatformKey::ArrowUp));
    }

    #[test]
    fn a_key_that_shows_a_hidden_caret_repaints() {
        let mut host = host();
        press(&mut host, PlatformKey::ArrowUp);
        assert!(host.app.blink.tick(), "the blink turns the caret off");
        assert!(!host.app.blink.on());
        assert!(press(&mut host, PlatformKey::ArrowUp));
        assert!(host.app.blink.on());
    }

    #[test]
    fn a_key_that_returns_to_live_history_repaints() {
        let mut host = host();
        press(&mut host, PlatformKey::ArrowUp);
        host.app.scroll_to(1, 5);
        assert_eq!(host.app.history_offset(1), 5);
        assert!(press(&mut host, PlatformKey::ArrowUp));
        assert_eq!(host.app.history_offset(1), 0);
    }

    struct Clip;

    impl super::super::clipboard::ClipboardIo for Clip {
        fn set_text(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn get_text(&mut self) -> Result<String, String> {
            Ok("pasted".into())
        }
    }

    #[test]
    fn terminal_ctrl_v_is_served_on_key_down() {
        let mut host = host();
        host.clipboard = super::super::clipboard::ClipboardWorker::new(std::sync::Arc::new(|| {
            Ok(Box::new(Clip) as Box<dyn super::super::clipboard::ClipboardIo>)
        }));
        host.app.clipboard_probe = || crate::clipboard::ClipboardKind::Text;
        press_with(&mut host, PlatformKey::Other, true, Some("v"));
        assert!(
            host.app.paste_request.is_none(),
            "the paste request was handed to the clipboard worker in the same event"
        );
        assert_eq!(host.clipboard.pending_reads(), 1);
    }

    #[test]
    fn a_polled_change_survives_a_no_op_key() {
        let backend = Null::default();
        let slot = backend.0.clone();
        let mut host = host_with(backend);
        press(&mut host, PlatformKey::ArrowUp);
        assert!(!press(&mut host, PlatformKey::ArrowUp));
        host.pane_resize
            .defer(&host.app.state, crate::desktop_model::GuiAction::NewPane);
        assert!(host.pane_resize.has_pending());
        *slot.lock().unwrap() = Some(crate::desktop_model::GuiState {
            frame: Some(std::sync::Arc::new(
                super::super::super::snapshot::sample_frame(),
            )),
            ..Default::default()
        });
        assert!(
            press(&mut host, PlatformKey::ArrowUp),
            "the poll that ran before the key is still reported"
        );
    }
}
