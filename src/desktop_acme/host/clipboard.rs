//! Clipboard service and background work of the desktop host.
use super::*;

impl Host {
    // ── Clipboard and background work ───────────────────────────────────────────────

    pub(super) fn serve_clipboard(&mut self) {
        if let Some(text) = self.app.copy_request.take() {
            let result = match &self.clipboard {
                Some(clipboard) => clipboard.set_text(&text),
                None => Err("unavailable".into()),
            };
            if let Err(error) = result {
                self.app.local_notice = Some(format!("clipboard: {error}"));
            }
        }
        match self.app.paste_request.take() {
            Some(PasteRequest::Text(target)) => {
                let text = self.clipboard.as_ref().and_then(|c| c.get_text().ok());
                let text = text.filter(|t| !t.is_empty());
                let pasted = text.is_some();
                if let Some(text) = text {
                    self.app.send(GuiAction::Paste { target, text });
                    self.app.wake_caret();
                }
                self.app.paste_finished(pasted);
            }
            Some(PasteRequest::Agent(target, kind)) => {
                let tx = self.clipboard_paths.0.clone();
                let remote = self.remote.clone();
                let spawned = std::thread::Builder::new()
                    .name("crewdesk-clipboard-agent".into())
                    .spawn(move || {
                        let result = crate::desktop_backend::clipboard_agent(&target);
                        let _ = tx.send(ClipboardResult::Agent(target, kind, result));
                        remote.wake();
                    });
                if let Err(error) = spawned {
                    self.app.local_notice = Some(format!("clipboard: {error}"));
                }
            }
            Some(PasteRequest::Paths(target, notice)) => self.read_clipboard_paths(target, notice),
            None => {}
        }
    }

    pub(super) fn read_clipboard_paths(&mut self, target: GridTarget, notice: String) {
        let tx = self.clipboard_paths.0.clone();
        let remote = self.remote.clone();
        let read = self.clipboard_reader;
        let spawned = std::thread::Builder::new()
            .name("crewdesk-clipboard-paths".into())
            .spawn(move || {
                let result = read();
                let _ = tx.send(ClipboardResult::Paths(target, notice, result));
                remote.wake();
            });
        if let Err(error) = spawned {
            self.app.local_notice = Some(format!("clipboard: {error}"));
        }
    }
}
