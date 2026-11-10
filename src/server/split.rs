//! Splitting a pane: the new pane is spawned beside the source pane.

use crate::server::*;

impl State {
    pub(super) fn split(
        &mut self,
        shared: &Shared,
        si: usize,
        dir: Dir,
        command: Option<String>,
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
        Self::submit_startup(shared, new_id, command, native_startup);
        Ok(new_id)
    }

    /// The command executor holds the state lock. Submit after it releases the lock.
    pub(super) fn submit_startup(
        shared: &Shared,
        pid: usize,
        command: Option<String>,
        native_startup: bool,
    ) {
        if !native_startup && let Some(command) = command {
            let shared = shared.clone();
            std::thread::spawn(move || {
                if let Err(error) = crate::api::pane::submit(&shared, pid, &command, 30) {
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
        let id = self.spawn_pane_with_shell(
            shared,
            body.h,
            body.w,
            cwd.as_deref(),
            &env,
            opts.shell.as_deref(),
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
