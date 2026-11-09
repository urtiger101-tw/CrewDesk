//! Server-owned agent profiles. Resolved environments never cross the wire.
use crate::api::ApiError;
use crate::config::Config;
use crate::server::State;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub mod cli;
#[cfg(test)]
mod tests;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentProfile {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub description: String,
}

impl std::fmt::Debug for AgentProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentProfile")
            .field("name", &self.name)
            .field("command", &self.command)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Config,
    Managed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub profile: AgentProfile,
    pub source: Source,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Resolved {
    pub env: BTreeMap<String, String>,
    pub command: String,
    pub cwd: Option<String>,
    pub profile: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    PowerShell,
    Posix,
}

impl AgentProfile {
    pub fn validate(&self) -> Result<(), ApiError> {
        if !valid_name(&self.name) {
            return Err(ApiError::invalid(
                "profile name must match [a-z0-9][a-z0-9_-]{0,31}",
            ));
        }
        let unsupported_char = |c: char| c.is_control() || matches!(c, '\u{2018}'..='\u{201b}');
        if self.command.trim().is_empty()
            || self.command.chars().count() > 1024
            || self.command.chars().any(unsupported_char)
        {
            return Err(ApiError::invalid(
                "profile command must be nonempty, at most 1024 characters and contain no control characters or smart quotes",
            ));
        }
        if self.args.len() > 64
            || self
                .args
                .iter()
                .any(|arg| arg.chars().count() > 1024 || arg.chars().any(unsupported_char))
        {
            return Err(ApiError::invalid(
                "profile args allow at most 64 values of at most 1024 characters without control characters or smart quotes",
            ));
        }
        if self.env.len() > 32 {
            return Err(ApiError::invalid("profile env allows at most 32 keys"));
        }
        crate::workspace::validate_env(&self.env)?;
        for key in self.env.keys() {
            let upper = key.to_ascii_uppercase();
            if upper.starts_with("CREW") || upper.starts_with("TMUXLIKE") {
                return Err(ApiError::invalid(
                    "profile env cannot override CrewDesk reserved keys",
                ));
            }
            if cfg!(windows) && upper == "USERPROFILE" {
                return Err(ApiError::invalid(
                    "USERPROFILE is fixed by CrewDesk on Windows; use the tool's own *_HOME variable",
                ));
            }
        }
        if self
            .cwd
            .as_ref()
            .is_some_and(|cwd| !Path::new(cwd).is_absolute() || cwd.contains('\0'))
        {
            return Err(ApiError::invalid(
                "profile cwd must be an absolute path without NUL",
            ));
        }
        if self.description.chars().count() > 160 {
            return Err(ApiError::invalid(
                "profile description must be at most 160 characters",
            ));
        }
        Ok(())
    }

    pub fn command_line(&self, kind: ShellKind) -> String {
        let quote = |word: &str| match kind {
            ShellKind::PowerShell => format!("'{}'", word.replace('\'', "''")),
            ShellKind::Posix => format!("'{}'", word.replace('\'', "'\\''")),
        };
        let words =
            std::iter::once(self.command.as_str()).chain(self.args.iter().map(String::as_str));
        let line = words.map(quote).collect::<Vec<_>>().join(" ");
        if kind == ShellKind::PowerShell {
            format!("& {line}")
        } else {
            line
        }
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

pub fn validate_all(profiles: &[AgentProfile]) -> Result<(), ApiError> {
    let mut names = std::collections::HashSet::new();
    for profile in profiles {
        profile.validate()?;
        if !names.insert(&profile.name) {
            return Err(ApiError::invalid(format!(
                "duplicate profile name: {}",
                profile.name
            )));
        }
    }
    Ok(())
}

#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct Managed {
    #[serde(default)]
    profiles: Vec<AgentProfile>,
}

pub fn managed_path() -> Result<PathBuf, ApiError> {
    crate::brand::paths()
        .map(|paths| paths.home.join("profiles.toml"))
        .map_err(|_| ApiError::new("profile_storage", "cannot resolve profiles.toml"))
}

pub fn load_all(cfg: &Config) -> Result<Vec<Loaded>, ApiError> {
    load_all_at(cfg, &managed_path()?)
}

pub fn load_all_at(cfg: &Config, path: &Path) -> Result<Vec<Loaded>, ApiError> {
    use std::io::Read;
    validate_all(&cfg.profiles)?;
    let managed = match std::fs::File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| ApiError::new("profile_storage", "cannot read profiles.toml"))?;
            if bytes.len() > 1024 * 1024 {
                return Err(ApiError::invalid("profiles.toml exceeds 1 MiB"));
            }
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| ApiError::invalid("invalid profiles.toml; original preserved"))?;
            let file: Managed = toml::from_str(text)
                .map_err(|_| ApiError::invalid("invalid profiles.toml; original preserved"))?;
            validate_all(&file.profiles)?;
            file.profiles
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            return Err(ApiError::new(
                "profile_storage",
                "cannot open profiles.toml",
            ));
        }
    };
    let mut loaded: Vec<_> = cfg
        .profiles
        .iter()
        .cloned()
        .map(|profile| Loaded {
            profile,
            source: Source::Config,
        })
        .collect();
    for profile in managed {
        if cfg
            .profiles
            .iter()
            .any(|configured| configured.name == profile.name)
        {
            return Err(ApiError::invalid(format!(
                "profile {} is defined in both config.toml and profiles.toml",
                profile.name
            )));
        }
        loaded.push(Loaded {
            profile,
            source: Source::Managed,
        });
    }
    Ok(loaded)
}

pub(super) fn edit_managed_at<T>(
    cfg: &Config,
    path: &Path,
    change: impl FnOnce(&mut Vec<AgentProfile>) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ApiError::invalid("invalid profiles path"))?;
    crate::net::devices::with_profile_lock(parent, |locked| {
        let mut managed: Vec<_> = load_all_at(cfg, path)
            .map_err(|e| anyhow::anyhow!(e.message))?
            .into_iter()
            .filter(|p| p.source == Source::Managed)
            .map(|p| p.profile)
            .collect();
        let result = change(&mut managed).map_err(|e| anyhow::anyhow!(e.message))?;
        validate_all(&managed).map_err(|e| anyhow::anyhow!(e.message))?;
        if managed
            .iter()
            .any(|p| cfg.profiles.iter().any(|c| c.name == p.name))
        {
            anyhow::bail!("profile name exists in config.toml; edit config.toml");
        }
        let text = toml::to_string_pretty(&Managed { profiles: managed })
            .map_err(|_| anyhow::anyhow!("cannot serialize profiles.toml"))?;
        if text.len() > 1024 * 1024 {
            anyhow::bail!("profiles.toml exceeds 1 MiB");
        }
        locked.write_atomic(name, text.as_bytes())?;
        Ok(result)
    })
    .map_err(|e| ApiError::new("profile_storage", e.to_string()))
}

pub(crate) fn resolve(
    st: &State,
    name: &str,
    explicit_env: BTreeMap<String, String>,
    explicit_command: Option<&str>,
    explicit_cwd: Option<String>,
) -> Result<Resolved, ApiError> {
    resolve_loaded(
        load_all(&st.cfg)?,
        name,
        explicit_env,
        explicit_command,
        explicit_cwd,
    )
}

fn resolve_loaded(
    profiles: Vec<Loaded>,
    name: &str,
    explicit_env: BTreeMap<String, String>,
    explicit_command: Option<&str>,
    explicit_cwd: Option<String>,
) -> Result<Resolved, ApiError> {
    if explicit_command.is_some() {
        return Err(ApiError::invalid(
            "--command and --profile are mutually exclusive",
        ));
    }
    crate::workspace::validate_env(&explicit_env)?;
    let Some(loaded) = profiles.iter().find(|p| p.profile.name == name) else {
        return Err(ApiError::new(
            "profile_not_found",
            format!(
                "unknown profile; available profiles: {}",
                profiles
                    .iter()
                    .map(|p| p.profile.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    };
    let profile = &loaded.profile;
    Ok(Resolved {
        env: crate::workspace::merged_env(&profile.env, explicit_env),
        command: profile.command_line(if cfg!(windows) {
            ShellKind::PowerShell
        } else {
            ShellKind::Posix
        }),
        cwd: explicit_cwd.or_else(|| profile.cwd.clone()),
        profile: profile.name.clone(),
    })
}

pub(crate) fn summaries(st: &State) -> Result<serde_json::Value, ApiError> {
    summaries_at(&st.cfg, &managed_path()?)
}

pub fn summaries_at(cfg: &Config, path: &Path) -> Result<serde_json::Value, ApiError> {
    let profiles: Vec<_> = load_all_at(cfg, path)?.iter().map(|loaded| serde_json::json!({"name":loaded.profile.name,"description":loaded.profile.description,"command":loaded.profile.command})).collect();
    Ok(serde_json::json!({"profiles":profiles}))
}
