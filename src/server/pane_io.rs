//! Writing input to panes, pastes and clipboard (OSC 52) handling.

use crate::server::*;

/// Normalise line endings and, when the pane asked for bracketed paste, wrap the text with
/// any embedded end marker removed so the payload cannot leave the bracket.
pub(super) fn frame_paste(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        let text = crate::desktop_protocol::strip_paste_end(&text);
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text
    }
}

impl State {
    /// Human input, typed or pasted: a keystroke has no reply to carry a failure, so nothing
    /// waits for the write. API input uses [`State::write_pane_checked`] and reports it.
    pub(crate) fn write_pane(&mut self, pid: usize, bytes: &[u8]) {
        if let Some(p) = self.panes.get_mut(&pid) {
            if !bytes.is_empty() {
                p.restored_shell = false;
            }
            if p.copy.is_some() {
                p.copy = None;
                p.parser.screen_mut().set_scrollback(0);
                self.dirty = true;
            }
            let _ = p.writer.write_all(bytes);
            let _ = p.writer.flush();
        }
    }

    pub(super) fn paste_data(&self, pid: usize, text: &str) -> String {
        let bp = self
            .panes
            .get(&pid)
            .is_some_and(|p| p.parser.screen().bracketed_paste());
        frame_paste(text, bp)
    }

    pub(crate) fn paste(&mut self, pid: usize, text: &str) {
        let data = self.paste_data(pid, text);
        self.write_pane(pid, data.as_bytes());
    }

    /// Legacy tmux `send-keys`: queue the bytes for the target's active pane. `guarded` applies
    /// the input guard. A caller that replies waits on the receipt after releasing the lock.
    pub(crate) fn queue_send_keys(
        &mut self,
        target: Option<&str>,
        literal: bool,
        keys: &[String],
        guarded: bool,
    ) -> Result<input_writer::Receipt, String> {
        let si = self.target_session(target)?;
        let pid = self.active_pane(si);
        if guarded {
            self.guard
                .refuse_text(pid)
                .map_err(|e| format!("{e}; send-keys was not delivered"))?;
        }
        let bytes: Vec<u8> = keys
            .iter()
            .flat_map(|k| commands::send_key_bytes(k, literal))
            .collect();
        self.write_pane_checked(pid, &bytes)
            .map_err(|e| format!("send-keys was not delivered: {e}"))
    }

    /// Checked writes, for input that must distinguish partial delivery from success.
    pub(crate) fn write_pane_checked(
        &mut self,
        pid: usize,
        bytes: &[u8],
    ) -> std::io::Result<input_writer::Receipt> {
        let p = self
            .panes
            .get_mut(&pid)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "pane closed"))?;
        if p.copy.is_some() {
            p.copy = None;
            p.parser.screen_mut().set_scrollback(0);
            self.dirty = true;
        }
        if !bytes.is_empty() {
            p.restored_shell = false;
        }
        p.writer.submit(bytes.to_vec())
    }

    pub(crate) fn paste_checked(
        &mut self,
        pid: usize,
        text: &str,
    ) -> std::io::Result<input_writer::Receipt> {
        let data = self.paste_data(pid, text);
        self.write_pane_checked(pid, data.as_bytes())
    }

    /// An app in a pane copied text with OSC 52 (e.g. a TUI's own mouse selection).
    /// The daemon never writes the system clipboard and does no client I/O here, under
    /// the server lock. Desktop clients showing the pane's workspace get the text through
    /// their own worker and write it only while their window has focus and the pane is on
    /// screen, as Windows Terminal does. Only the active pane of its window may copy, and
    /// `osc52 = false` turns app copies off. Terminal clients are not forwarded OSC 52:
    /// their writes run under this lock, so that needs a per-client writer first.
    pub(crate) fn app_clipboard(&mut self, pane: usize, text: String) -> usize {
        if text.is_empty() || !self.cfg.osc52 {
            return 0;
        }
        let Some((si, _)) = self.locate(pane) else {
            return 0;
        };
        if self.active_pane(si) != pane {
            return 0;
        }
        let workspace = self.sessions[si].id;
        self.desktop.app_clipboard(workspace, pane, &text)
    }

    pub(crate) fn set_clipboard(&mut self, cid: usize, text: String) {
        let n = text.chars().count();
        if self.cfg.osc52 {
            let seq = copy::osc52(&text);
            for c in self.clients.values_mut() {
                if let Some(outbox) = c.sender.outbox() {
                    outbox.clipboard(&seq);
                }
            }
        }
        self.buffer = Some(text);
        let lang = self.client_lang(cid);
        let copied = crate::i18n::trf(
            lang,
            "messages.copied",
            &[("n", &n as &dyn std::fmt::Display)],
        );
        self.ok_message(cid, copied);
    }
}
