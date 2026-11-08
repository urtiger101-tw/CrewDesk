//! The shared controller plus the Slint key adapter (`SlintKeys::key`).
use super::input::{self, KeyEvent};
pub use crate::desktop_view::controller::App;

pub trait SlintKeys {
    /// Returns true when the key was a terminal chord and has been forwarded.
    fn key(&mut self, text: &str, ctrl: bool, alt: bool, shift: bool, repeat: bool) -> bool;
}

impl SlintKeys for App {
    fn key(&mut self, text: &str, ctrl: bool, alt: bool, shift: bool, repeat: bool) -> bool {
        let Some((key, modifiers)) = input::map(&KeyEvent {
            text,
            ctrl,
            alt,
            shift,
        }) else {
            return false;
        };
        self.forward_key(key, modifiers, repeat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_model::{DesktopBackend, GuiAction, GuiState};
    use std::sync::{Arc, Mutex};

    struct Fake {
        sent: Arc<Mutex<Vec<GuiAction>>>,
        next: Option<GuiState>,
    }

    impl DesktopBackend for Fake {
        fn poll(&mut self) -> Option<GuiState> {
            self.next.take()
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            self.sent.lock().unwrap().push(action);
            Ok(())
        }
    }

    pub(crate) fn sample_state() -> GuiState {
        let frame = crate::desktop_view::sample::sample_frame();
        GuiState {
            frame: Some(Arc::new(frame)),
            ..Default::default()
        }
    }

    fn app() -> (App, Arc<Mutex<Vec<GuiAction>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut app = App::new(
            Box::new(Fake {
                sent: sent.clone(),
                next: Some(sample_state()),
            }),
            false,
        );
        assert!(app.poll());
        (app, sent)
    }

    #[test]
    fn keys_text_and_paste_target_the_active_pane() {
        let (mut app, sent) = app();
        assert!(app.key("\n", false, false, false, false));
        assert!(
            !app.key("a", false, false, false, false),
            "plain text belongs to the IME field"
        );
        app.text("注音");
        app.text("line1\nline2");
        let sent = sent.lock().unwrap();
        assert!(matches!(&sent[0], GuiAction::Key { target, .. } if target.pane_id == 1));
        assert!(matches!(&sent[1], GuiAction::TextCommit { text, .. } if text == "注音"));
        assert!(matches!(&sent[2], GuiAction::Paste { .. }));
    }

    #[test]
    fn resize_is_sent_once_per_size_and_history_is_clamped() {
        let (mut app, sent) = app();
        app.viewport(100, 30);
        app.viewport(100, 30);
        app.scroll(1, 3);
        app.scroll(1, -10);
        let sent = sent.lock().unwrap();
        assert_eq!(
            sent.iter()
                .filter(|a| matches!(a, GuiAction::Resize { .. }))
                .count(),
            1
        );
        assert!(
            sent.iter()
                .any(|a| matches!(a, GuiAction::History { offset: 3, .. }))
        );
        assert!(
            sent.iter()
                .any(|a| matches!(a, GuiAction::History { offset: 0, .. }))
        );
    }

    #[test]
    fn pointer_is_dropped_without_mouse_protocol() {
        let (mut app, sent) = app();
        app.pointer(1, 2, 3, "left", "press");
        assert!(sent.lock().unwrap().is_empty());
    }
}
