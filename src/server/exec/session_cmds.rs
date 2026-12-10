//! `exec` arms for session, window and pane lifecycle: split, new, rename, confirm and kill.

use crate::server::*;

impl State {
    pub(super) fn exec_session_cmds(
        &mut self,
        shared: &Shared,
        cid: usize,
        si: usize,
        cmd: Cmd,
    ) -> Result<Option<Cmd>, String> {
        let e = |e: anyhow::Error| e.to_string();
        match cmd {
            Cmd::SplitWindow {
                horizontal,
                command,
            } => {
                // Reached from the human `:` prompt and the human key bindings (`State::exec`
                // from `input::run_line` / the command prompt). Programmatic callers check the
                // guard themselves before they get here: the JSON API in
                // `api::pane::layout`, the socket CLI in `conn::run_cli_command` and
                // `workspace::handle`. Desktop actions are human input, like this prompt.
                self.split(
                    shared,
                    si,
                    if horizontal { Dir::H } else { Dir::V },
                    command,
                    StartupSource::Human,
                )
                .map_err(e)?;
            }
            Cmd::NewWindow { name, command } => {
                self.new_window(shared, si, name, command, StartupSource::Human)
                    .map_err(e)?;
            }
            Cmd::RenameWindow(None) | Cmd::RenameSession(None) | Cmd::CommandPrompt => {
                let s = &self.sessions[si];
                let (kind, buf) = match cmd {
                    Cmd::RenameWindow(_) => {
                        (PromptKind::RenameWindow, s.windows[s.active].name.clone())
                    }
                    Cmd::RenameSession(_) => (PromptKind::RenameSession, s.name.clone()),
                    _ => (PromptKind::Command, String::new()),
                };
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.prompt = Some(Prompt::new(kind, buf));
                }
            }
            Cmd::RenameWindow(Some(n)) => {
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                w.manual_name = !n.is_empty();
                if !n.is_empty() {
                    w.name = n;
                }
            }
            Cmd::RenameSession(Some(n)) => {
                if n.is_empty() || n.contains(':') {
                    return Err("invalid session name".into());
                }
                if self.sidx(&n).is_some_and(|i| i != si) {
                    return Err(format!("duplicate session: {n}"));
                }
                let old = std::mem::replace(&mut self.sessions[si].name, n.clone());
                for c in self.clients.values_mut() {
                    if c.session == old {
                        c.session = n.clone();
                    }
                }
            }
            Cmd::KillPane => {
                let pid = self.active_pane(si);
                self.pane_exited(pid);
            }
            Cmd::KillWindow { target } => {
                let (s, w) = self.window_for(Some(si), target.as_deref())?;
                self.kill_window_at(s, w);
            }
            Cmd::KillSession { target } => {
                let s = self.kill_session_target(si, target.as_deref())?;
                self.kill_session(s);
            }
            Cmd::NextAttention { backward } => self.next_attention(cid, si, backward),
            Cmd::LastPane => self.last_pane(cid),
            Cmd::ConfirmBefore { prompt, command } => {
                if !self.cfg.confirm_close {
                    // confirm-close off: the command runs at once, as if typed
                    return self
                        .exec(shared, cid, commands::parse(&command)?)
                        .map(|()| None);
                }
                // the target is bound now: `y` later runs `pending`, and kill-pane also
                // refuses when the active pane has moved (`expect_pane`)
                let target = self.confirm_target(si, &command)?;
                let lang = self.client_lang(cid);
                let text = match prompt {
                    Some(p) => p,
                    None => self.confirm_prompt_text(si, &command, lang)?,
                };
                if let Some(c) = self.clients.get_mut(&cid) {
                    let mut p = Prompt::confirm(text, target.pending);
                    p.expect_pane = target.expect_pane;
                    c.prompt = Some(p);
                }
            }
            Cmd::KillServer => {
                crate::persist::clear();
                while !self.sessions.is_empty() {
                    self.kill_session(0);
                }
                // Flush queued ANSI `Exit` messages before the process ends.
                self.finish_shutdown();
            }
            other => return Ok(Some(other)),
        }
        self.mark_dirty();
        Ok(None)
    }
}
