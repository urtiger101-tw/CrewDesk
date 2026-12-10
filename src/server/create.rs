//! Creating sessions, workspaces, windows and tabs.

use crate::server::*;

impl State {
    pub(crate) fn new_session(
        &mut self,
        shared: &Shared,
        name: Option<String>,
        cols: u16,
        rows: u16,
        cwd: Option<String>,
    ) -> Result<String> {
        self.new_workspace(shared, name, (cols, rows), cwd, Launch::default(), true)
    }

    pub(crate) fn allocate_workspace_id(&mut self) -> Result<usize> {
        self.next_workspace_id = self
            .next_workspace_id
            .checked_add(1)
            .ok_or_else(|| anyhow!("workspace identifiers exhausted"))?;
        Ok(self.next_workspace_id)
    }

    pub(crate) fn allocate_tab_id(&mut self) -> Result<usize> {
        self.next_tab_id = self
            .next_tab_id
            .checked_add(1)
            .ok_or_else(|| anyhow!("tab identifiers exhausted"))?;
        Ok(self.next_tab_id)
    }

    pub(crate) fn new_workspace(
        &mut self,
        shared: &Shared,
        name: Option<String>,
        size: (u16, u16),
        cwd: Option<String>,
        launch: Launch,
        focus: bool,
    ) -> Result<String> {
        let Launch {
            env,
            shell,
            profile,
            profile_env,
            account,
        } = launch;
        let name = match name {
            Some(n) => {
                if self.sidx(&n).is_some() {
                    return Err(anyhow!(
                        "duplicate session: {n}; attach to it with: crew attach -t {}",
                        commands::quote(&n)
                    ));
                }
                n
            }
            None => (0..)
                .map(|i: u32| i.to_string())
                .find(|n| self.sidx(n).is_none())
                .unwrap(),
        };
        let id = self.allocate_workspace_id()?;
        let old_recent = self.sessions.iter().map(|s| s.last_used).min();
        let sidebar = self.cfg.sidebar;
        self.sessions.push(Session {
            id,
            name: name.clone(),
            windows: vec![],
            active: 0,
            cols: size.0.max(10),
            rows: size.1.max(3),
            sidebar,
            cwd,
            env,
            last_used: Instant::now(),
        });
        let si = self.sessions.len() - 1;
        if let Err(e) = self.new_tab(
            shared,
            si,
            None,
            None,
            Launch {
                shell,
                profile,
                profile_env,
                account,
                ..Launch::default()
            },
            true,
        ) {
            self.sessions.pop();
            return Err(e);
        }
        if !focus && let Some(old) = old_recent {
            self.sessions[si].last_used = old.checked_sub(Duration::from_nanos(1)).unwrap_or(old);
        }
        self.events.record(
            "workspace.created",
            None,
            serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(id), "name": name,
            }),
        );
        Ok(name)
    }

    pub(crate) fn new_window(
        &mut self,
        shared: &Shared,
        si: usize,
        name: Option<String>,
        command: Option<String>,
        source: StartupSource,
    ) -> Result<usize> {
        let shell = crate::workspace::startup_shell(self, command.as_deref())
            .map_err(|e| anyhow!(e.message))?;
        let native_startup = shell.is_some();
        self.new_tab(
            shared,
            si,
            name,
            None,
            Launch {
                shell,
                ..Launch::default()
            },
            true,
        )?;
        let pid = self.active_pane(si);
        Self::submit_startup(shared, pid, command, native_startup, source);
        Ok(pid)
    }

    /// Create a tab with optional cwd/env overrides without changing another tab's identity.
    pub(crate) fn new_tab(
        &mut self,
        shared: &Shared,
        si: usize,
        name: Option<String>,
        cwd: Option<String>,
        launch: Launch,
        focus: bool,
    ) -> Result<usize> {
        let area = self.pane_area(&self.sessions[si]);
        let cwd = cwd.or_else(|| self.sessions[si].cwd.clone());
        let explicit_env = launch.env;
        let profile = launch.profile;
        let workspace_env =
            crate::workspace::merged_env(&self.sessions[si].env, explicit_env.clone());
        let env =
            crate::workspace::merged_env(&launch.profile_env.unwrap_or_default(), workspace_env);
        let tid = self.allocate_tab_id()?;
        let id = if env.is_empty() && launch.shell.is_none() && launch.account.is_none() {
            self.spawn_pane(shared, area.h, area.w, cwd.as_deref())?
        } else {
            self.spawn_pane_with_shell(
                shared,
                area.h,
                area.w,
                cwd.as_deref(),
                &env,
                launch.shell.as_deref(),
                launch.account.as_deref(),
            )?
        };
        let pane = self.panes.get_mut(&id).expect("newly spawned pane");
        if profile.is_some() {
            pane.env = explicit_env;
        }
        pane.profile = profile;
        let manual = name.is_some();
        let name = name.unwrap_or_else(|| self.shell_name());
        let s = &mut self.sessions[si];
        s.windows.push(Window {
            id: tid,
            name,
            manual_name: manual,
            layout: Node::Leaf(id),
            active: id,
            zoomed: false,
            layout_preset: None,
        });
        if focus {
            s.active = s.windows.len() - 1;
        }
        self.events.record(
            "tab.created",
            Some(id),
            serde_json::json!({
                "workspace_id": crate::workspace::workspace_id_str(s.id),
                "tab_id": crate::workspace::tab_id_str(tid),
            }),
        );
        self.relayout(si);
        Ok(tid)
    }
}
