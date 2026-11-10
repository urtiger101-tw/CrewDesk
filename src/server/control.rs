//! Session switching, config reload, target resolution and pane capture.

use crate::server::*;

impl State {
    pub(crate) fn switch_session(&mut self, cid: usize, ni: usize) {
        let Some(si) = self.client_si(cid) else {
            return;
        };
        let previous_workspace = self.sessions[si].id;
        let selected_workspace = self.sessions[ni].id;
        self.desktop
            .shared_workspace_changed(previous_workspace, selected_workspace);
        let (cols, rows) = (self.sessions[si].cols, self.sessions[si].rows);
        let s = &mut self.sessions[ni];
        s.cols = cols;
        s.rows = rows;
        s.last_used = Instant::now();
        let name = s.name.clone();
        if let Some(c) = self.clients.get_mut(&cid) {
            c.session = name;
            c.drag = None;
            c.frame.invalidate();
        }
        self.relayout(ni);
    }

    pub fn reload_config(&mut self, path: Option<&str>) -> Result<String, String> {
        let source = load_config_source(path)?;
        self.apply_config_source(source)
    }

    /// Apply a config file that `load_config_source` already read. Call with the hub lock held.
    pub(crate) fn apply_config_source(&mut self, source: ConfigSource) -> Result<String, String> {
        let ConfigSource { path: p, body } = source;
        match body {
            ConfigBody::Toml(cfg) => {
                self.cfg = *cfg;
                let (b, errs) = self.cfg.bindings();
                self.bindings = b;
                let mut errs = errs;
                for c in self.cfg.commands.clone() {
                    if let Err(e) = commands::parse(&c).and_then(|cmd| self.exec_global(cmd)) {
                        errs.push(e);
                    }
                }
                self.relayout_all();
                if errs.is_empty() {
                    Ok(format!("sourced {}", p.display()))
                } else {
                    Err(errs.join("; "))
                }
            }
            ConfigBody::Lines(text) => {
                let mut errs = vec![];
                for line in text.lines() {
                    if commands::tokenize(line).is_empty() {
                        continue;
                    }
                    if let Err(e) = commands::parse(line).and_then(|cmd| self.exec_global(cmd)) {
                        errs.push(e);
                    }
                }
                self.relayout_all();
                if errs.is_empty() {
                    Ok(format!("sourced {}", p.display()))
                } else {
                    Err(errs.join("; "))
                }
            }
        }
    }

    pub(crate) fn target_session(&self, target: Option<&str>) -> Result<usize, String> {
        match target {
            Some(t) => {
                let name = t.split([':', '.']).next().unwrap_or(t);
                self.sidx(name)
                    .ok_or_else(|| format!("can't find session: {name}"))
            }
            None => self
                .sessions
                .iter()
                .enumerate()
                .max_by_key(|(_, s)| (s.last_used, s.id))
                .map(|(i, _)| i)
                .ok_or_else(|| "no sessions".to_string()),
        }
    }

    /// Visible text of the active pane of a session (like `tmux capture-pane -p`).
    pub fn capture(&self, target: Option<&str>) -> Result<String, String> {
        let si = self.target_session(target)?;
        let p = self.panes.get(&self.active_pane(si)).ok_or("no pane")?;
        let mut out = String::new();
        for line in p.parser.screen().contents().lines() {
            out.push_str(line.trim_end());
            out.push('\n');
        }
        while out.ends_with("\n\n") {
            out.pop();
        }
        Ok(out)
    }
}

/// A config file that has been resolved and read, waiting to be applied to a `State`.
pub(crate) struct ConfigSource {
    path: std::path::PathBuf,
    body: ConfigBody,
}

enum ConfigBody {
    // Boxed so the variant sizes stay close (clippy::large_enum_variant).
    Toml(Box<Config>),
    Lines(String),
}

/// Resolve `path` (or the private daemon config) and read it. Needs no hub state, so it can run
/// before the hub lock is taken. Errors are the same as `State::reload_config` reports.
pub(crate) fn load_config_source(path: Option<&str>) -> Result<ConfigSource, String> {
    let p = match path {
        Some(p) => {
            crate::brand::external_path(std::path::Path::new(p)).map_err(|error| error.message)?
        }
        None => config_path().map_err(|error| error.message)?,
    };
    let is_toml = p.extension().is_some_and(|e| e == "toml");
    let body = if is_toml {
        let cfg = if p.exists() {
            Config::load_from(&p)?
        } else {
            Config::default()
        };
        ConfigBody::Toml(Box::new(cfg))
    } else {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        ConfigBody::Lines(text)
    };
    Ok(ConfigSource { path: p, body })
}
