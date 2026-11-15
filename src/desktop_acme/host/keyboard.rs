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
            let clip = self.clipboard.as_ref().and_then(|c| c.get_text().ok());
            let machine = matches!(self.dialog, Dialog::Machines(_));
            if let (Some(field), Some(clip)) = (lan::editable_field(&mut self.dialog), clip) {
                let line = if machine {
                    field.machine_paste(&clip)
                } else {
                    clip.lines().next().unwrap_or_default().to_owned()
                };
                insert(field, &line);
            }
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
