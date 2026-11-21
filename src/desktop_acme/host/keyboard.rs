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

    struct Null;

    impl DesktopBackend for Null {
        fn poll(&mut self) -> Option<crate::desktop_model::GuiState> {
            None
        }
        fn send(&mut self, _: crate::desktop_model::GuiAction) -> Result<(), String> {
            Ok(())
        }
    }

    fn host() -> Host {
        let mut app = App::new(Box::new(Null), false);
        app.state.frame = Some(std::sync::Arc::new(
            super::super::super::snapshot::sample_frame(),
        ));
        Host::new(app, Remote::default(), WindowConfig::default())
    }

    fn press(host: &mut Host, key: PlatformKey) -> bool {
        host.event(PlatformEvent::Key {
            window: WindowId(1),
            key,
            pressed: true,
            shift: false,
            ctrl: false,
            alt: false,
            meta: false,
            repeat: false,
            text: None,
            character: None,
        })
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
}
