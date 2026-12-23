//! Splitting a pane: the new pane is spawned beside the source pane.

use crate::server::*;

/// Who asked for a create whose `command` runs in the new pane.
///
/// The input guard stops API-shaped input from driving a pane. A command line a person typed at
/// the `:` prompt (`State::exec` from `input::run_line` / the command prompt) is human input, so
/// its typed startup command keeps the human exemption: it is typed even during pause-all or when
/// a hold covers the pane, and so is a create the person clicked in the desktop app. Every
/// programmatic entry (the JSON API, the socket CLI) stays guarded. These call sites *also* refuse before creating anything
/// (`guard::admit_startup_command`, `server::conn::cli_startup_command_guard`), so the human
/// exemption never un-guards a programmatic path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupSource {
    Human,
    Programmatic,
}

/// Longest wait for a new pane's shell to draw something before its startup command is typed.
const STARTUP_OUTPUT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// A shell that has drawn nothing yet may not be reading its console input yet: ConPTY can drop
/// text typed while cmd.exe or a POSIX shell is still starting, so a slow machine lost the
/// startup command. Wait, without holding the state lock between checks, until the pane shows
/// any output (normally the prompt), or until `limit`, then type anyway as before. A pane that
/// is gone ends the wait; the submit then reports it.
fn wait_for_first_output(shared: &Shared, pid: usize, limit: std::time::Duration) {
    let deadline = std::time::Instant::now() + limit;
    loop {
        let ready = crate::api::lock(shared)
            .panes
            .get(&pid)
            .is_none_or(|pane| !pane.parser.screen().contents().trim().is_empty());
        if ready || std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

impl State {
    pub(super) fn split(
        &mut self,
        shared: &Shared,
        si: usize,
        dir: Dir,
        command: Option<String>,
        source: StartupSource,
    ) -> Result<usize> {
        let pid = self.active_pane(si);
        let shell = crate::workspace::startup_shell(self, command.as_deref())
            .map_err(|e| anyhow!(e.message))?;
        let native_startup = shell.is_some();
        let new_id = self.split_pane(
            shared,
            pid,
            dir,
            SplitOptions {
                focus: true,
                shell,
                ..SplitOptions::default()
            },
        )?;
        Self::submit_startup(shared, new_id, command, native_startup, source);
        Ok(new_id)
    }

    /// The command executor holds the state lock. Submit after it releases the lock.
    pub(super) fn submit_startup(
        shared: &Shared,
        pid: usize,
        command: Option<String>,
        native_startup: bool,
        source: StartupSource,
    ) {
        if !native_startup && let Some(command) = command {
            let shared = shared.clone();
            std::thread::spawn(move || {
                wait_for_first_output(&shared, pid, STARTUP_OUTPUT_WAIT);
                let submitted = match source {
                    StartupSource::Human => {
                        crate::api::pane::submit_human(&shared, pid, &command, 30)
                    }
                    StartupSource::Programmatic => {
                        crate::api::pane::submit(&shared, pid, &command, 30)
                    }
                };
                if let Err(error) = submitted {
                    crate::log!("pane {pid}: startup command failed: {}", error.message);
                }
            });
        }
    }

    /// Split pane `pid` (the new pane goes right/below). `ratio` = share of the existing pane.
    /// cwd defaults to the source pane's start dir. Returns the new pane id.
    pub(crate) fn split_pane(
        &mut self,
        shared: &Shared,
        pid: usize,
        dir: Dir,
        opts: SplitOptions,
    ) -> Result<usize> {
        let (si, wi) = self.locate(pid).ok_or_else(|| anyhow!("pane not found"))?;
        let s = &self.sessions[si];
        let current = &s.windows[wi];
        let pending_id = self.next_id + 1;
        let mut layout = current.layout.clone();
        layout.split_with(
            pid,
            pending_id,
            dir,
            opts.ratio.unwrap_or(0.5).clamp(0.05, 0.95),
        );
        // Refused before anything is spawned: a deeper tree is saved but cannot be reopened.
        let depth = layout.depth();
        if depth > crate::layout::MAX_SPLIT_DEPTH && depth > current.layout.depth() {
            return Err(anyhow!(
                "this tab already nests {} splits, the limit; open a new tab instead",
                crate::layout::MAX_SPLIT_DEPTH - 1
            ));
        }
        let preview = Window {
            id: current.id,
            name: current.name.clone(),
            manual_name: current.manual_name,
            layout,
            active: current.active,
            zoomed: false,
            layout_preset: None,
        };
        // ConPTY can retain its creation width through shell startup even after an
        // immediate resize. Start at the final body size so wrapping matches the parser.
        let body = self
            .visible_rects(s, &preview)
            .into_iter()
            .find(|(id, _)| *id == pending_id)
            .unwrap()
            .1;
        let cwd = opts
            .cwd
            .or_else(|| self.panes.get(&pid).and_then(|p| p.cwd.clone()))
            .or_else(|| self.sessions[si].cwd.clone());
        let inherited_env = self
            .panes
            .get(&pid)
            .map(|p| p.env.clone())
            .unwrap_or_default();
        let requested_profile = opts.profile.is_some();
        let profile = opts
            .profile
            .or_else(|| self.panes.get(&pid).and_then(|p| p.profile.clone()));
        let explicit_env = if profile.is_some() {
            crate::workspace::merged_env(&inherited_env, opts.env)
        } else {
            let mut env = inherited_env;
            env.extend(opts.env);
            env
        };
        let profile_env = match opts.profile_env {
            Some(env) => env,
            None => match profile.as_deref() {
                Some(name) => {
                    match crate::profile::resolve(self, name, BTreeMap::new(), None, cwd.clone()) {
                        Ok(resolved) => resolved.env,
                        Err(error) if !requested_profile && error.code == "profile_not_found" => {
                            BTreeMap::new()
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
                None => BTreeMap::new(),
            },
        };
        let env = if profile.is_some() {
            let workspace_env =
                crate::workspace::merged_env(&self.sessions[si].env, explicit_env.clone());
            crate::workspace::merged_env(&profile_env, workspace_env)
        } else {
            explicit_env.clone()
        };
        // An explicit account wins; otherwise the split keeps the source pane's account
        // unless the caller dropped it. An inherited account that is no longer registered
        // fails the split instead of silently using the default login.
        let account = if opts.no_account {
            None
        } else {
            opts.account
                .or_else(|| self.panes.get(&pid).and_then(|p| p.account.clone()))
        };
        let id = self.spawn_pane_with_shell(
            shared,
            body.h,
            body.w,
            cwd.as_deref(),
            &env,
            opts.shell.as_deref(),
            account.as_deref(),
        )?;
        let pane = self.panes.get_mut(&id).expect("newly spawned split pane");
        if profile.is_some() {
            pane.env = explicit_env;
        }
        pane.profile = profile;
        let w = &mut self.sessions[si].windows[wi];
        w.layout = preview.layout;
        w.layout_preset = None;
        w.zoomed = false;
        if opts.focus {
            self.focus_pane(id);
        }
        self.relayout(si);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{MAX_SPLIT_DEPTH, Node};

    #[test]
    fn a_split_that_could_not_be_reopened_is_refused_before_it_spawns() {
        let (mut state, _, _) = crate::server::mock_pane_state();
        let mut layout = Node::Leaf(9);
        for id in 0..MAX_SPLIT_DEPTH - 1 {
            assert!(layout.split_with(9, 1000 + id, Dir::H, 0.5));
        }
        assert_eq!(layout.depth(), MAX_SPLIT_DEPTH);
        let (si, wi) = state.locate(9).unwrap();
        state.sessions[si].windows[wi].layout = layout.clone();
        let panes = state.panes.len();
        let shared: Shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let mut state = shared.lock().unwrap();
        let error = state
            .split_pane(&shared, 9, Dir::H, SplitOptions::default())
            .unwrap_err();
        assert!(error.to_string().contains("open a new tab"), "{error}");
        assert_eq!(state.panes.len(), panes);
        assert_eq!(state.sessions[si].windows[wi].layout, layout);
    }
}
