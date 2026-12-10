//! Login accounts. A profile says what a pane launches; an account says whose sign-ins it uses.
//!
//! An account is a name registered in `CREWDESK_HOME/accounts.toml` plus a data root,
//! `CREWDESK_HOME/accounts/<name>/`, with one directory per tool. Only the name crosses the
//! wire or reaches the state file: the server derives every path from it when it spawns a pane.
use crate::api::ApiError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub mod cli;
#[cfg(test)]
mod tests;

/// Non-secret marker naming the account in effect. Set by the server only.
pub const MARKER_ENV: &str = "CREWDESK_ACCOUNT";
/// Per-tool directories created under each account's data root.
pub const TOOL_DIRS: [&str; 4] = ["claude", "codex", "gh", "gemini"];
/// Login files whose presence (never their content) `account list` reports, per tool.
pub const LOGIN_FILES: [(&str, &str); 3] = [
    ("claude", "claude/.credentials.json"),
    ("codex", "codex/auth.json"),
    ("gh", "gh/hosts.yml"),
];
/// Written once to `codex/config.toml` so Codex keeps its sign-in in the account directory
/// instead of the shared Windows Credential Manager. Never overwrites an existing file.
pub const CODEX_SEED: &str = "# Written by `crewdesk-hub account add`: keep this account's Codex sign-in in\n# auth.json here instead of the shared OS credential store.\ncli_auth_credentials_store = \"file\"\n";
const STORAGE: &str = "account_storage";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Account {
    pub fn validate(&self) -> Result<(), ApiError> {
        if !valid_name(&self.name) {
            return Err(ApiError::invalid(
                "account name must match [a-z0-9][a-z0-9_-]{0,31}",
            ));
        }
        if self
            .description
            .as_ref()
            .is_some_and(|d| d.chars().count() > 160 || d.chars().any(char::is_control))
        {
            return Err(ApiError::invalid(
                "account description must be at most 160 characters without control characters",
            ));
        }
        Ok(())
    }
}

/// Same rule as profile names, `[a-z0-9][a-z0-9_-]{0,31}`, minus the Windows reserved device
/// names, so a name is always one safe directory name and one safe environment value. The
/// device names are refused on every platform: registry and state files move between machines.
pub fn valid_name(name: &str) -> bool {
    crate::profile::valid_name(name) && !reserved_device_name(name)
}

fn reserved_device_name(name: &str) -> bool {
    matches!(name, "con" | "prn" | "aux" | "nul")
        || name
            .strip_prefix("com")
            .or_else(|| name.strip_prefix("lpt"))
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
}

/// The variables an account sets besides its marker. A hub that was itself started from an
/// account pane inherits them; plain panes of such a hub must not.
pub const ENV_KEYS: [&str; 5] = [
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "GH_CONFIG_DIR",
    "GEMINI_CLI_HOME",
    "GCM_NAMESPACE",
];

#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct Managed {
    #[serde(default)]
    accounts: Vec<Account>,
}

pub(crate) fn home() -> Result<PathBuf, ApiError> {
    crate::brand::paths()
        .map(|paths| paths.home.clone())
        .map_err(|_| ApiError::new(STORAGE, "cannot resolve CREWDESK_HOME"))
}

pub fn managed_path_in(home: &Path) -> PathBuf {
    home.join("accounts.toml")
}

/// The account's data root. `name` must be valid.
pub fn root_in(home: &Path, name: &str) -> PathBuf {
    home.join("accounts").join(name)
}

fn validate_all(accounts: &[Account]) -> Result<(), ApiError> {
    let mut names = std::collections::HashSet::new();
    for account in accounts {
        account.validate()?;
        if !names.insert(&account.name) {
            return Err(ApiError::invalid(format!(
                "duplicate account name: {}",
                account.name
            )));
        }
    }
    Ok(())
}

pub fn load_at(path: &Path) -> Result<Vec<Account>, ApiError> {
    let Some(text) = crate::managed_toml::read_bounded(path, STORAGE)? else {
        return Ok(Vec::new());
    };
    let file: Managed = toml::from_str(&text)
        .map_err(|_| ApiError::invalid("invalid accounts.toml; original preserved"))?;
    validate_all(&file.accounts)?;
    Ok(file.accounts)
}

/// Change the registry under the storage lock; the result is validated before it is written.
pub(crate) fn edit_at<T>(
    path: &Path,
    change: impl FnOnce(&mut Vec<Account>) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    crate::managed_toml::edit_locked(path, STORAGE, || {
        let mut accounts = load_at(path).map_err(|e| anyhow::anyhow!(e.message))?;
        let result = change(&mut accounts).map_err(|e| anyhow::anyhow!(e.message))?;
        validate_all(&accounts).map_err(|e| anyhow::anyhow!(e.message))?;
        let text = toml::to_string_pretty(&Managed { accounts })
            .map_err(|_| anyhow::anyhow!("cannot serialize accounts.toml"))?;
        Ok((result, text))
    })
}

/// The environment an account pane receives, derived from the name only. `home` is the
/// CrewDesk home as a child process should see it.
pub fn env_for_in(home: &Path, name: &str) -> BTreeMap<String, String> {
    let root = root_in(home, name);
    let dir = |tool: &str| root.join(tool).to_string_lossy().into_owned();
    BTreeMap::from([
        ("CLAUDE_CONFIG_DIR".to_owned(), dir("claude")),
        ("CODEX_HOME".to_owned(), dir("codex")),
        ("GH_CONFIG_DIR".to_owned(), dir("gh")),
        ("GEMINI_CLI_HOME".to_owned(), dir("gemini")),
        ("GCM_NAMESPACE".to_owned(), format!("crewdesk-{name}")),
        (MARKER_ENV.to_owned(), name.to_owned()),
    ])
}

/// The error for a name that is not registered; it names the command that registers it.
pub fn unknown(name: &str) -> ApiError {
    ApiError::new(
        "account_not_found",
        format!(
            "unknown account {name:?}; register it with: crewdesk-hub account add {}",
            if valid_name(name) { name } else { "NAME" }
        ),
    )
}

/// The registered account's pane environment, or `account_not_found`.
pub(crate) fn resolve(name: &str) -> Result<BTreeMap<String, String>, ApiError> {
    let home = home()?;
    resolve_in(&home, name)
}

pub(crate) fn resolve_in(home: &Path, name: &str) -> Result<BTreeMap<String, String>, ApiError> {
    if !valid_name(name) {
        return Err(unknown(name));
    }
    if !load_at(&managed_path_in(home))?
        .iter()
        .any(|account| account.name == name)
    {
        return Err(unknown(name));
    }
    let child_home = crate::process_path::for_child(home)?;
    Ok(env_for_in(&child_home, name))
}

/// Fail with `account_not_found` unless `name` is registered.
pub(crate) fn require(name: &str) -> Result<(), ApiError> {
    resolve(name).map(|_| ())
}

/// `Request::AccountList`: names and descriptions only, never paths or login state.
pub(crate) fn summaries() -> Result<serde_json::Value, ApiError> {
    summaries_at(&managed_path_in(&home()?))
}

pub fn summaries_at(path: &Path) -> Result<serde_json::Value, ApiError> {
    let accounts: Vec<_> = load_at(path)?
        .iter()
        .map(|a| serde_json::json!({"name": a.name, "description": a.description}))
        .collect();
    Ok(serde_json::json!({ "accounts": accounts }))
}

fn linked(path: &Path) -> std::io::Result<bool> {
    std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink())
}

/// Create the account's data root (private ACL) and its tool directories, and seed
/// `codex/config.toml` when it does not exist. Existing files are never touched.
pub(crate) fn create_data_dirs(home: &Path, name: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(valid_name(name), "invalid account name");
    let root = root_in(home, name);
    let accounts = root.parent().expect("account root has a parent");
    std::fs::create_dir_all(accounts)?;
    anyhow::ensure!(
        !linked(accounts)?,
        "refusing to use a linked accounts directory: {}",
        accounts.display()
    );
    match std::fs::create_dir(&root) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            anyhow::ensure!(
                !linked(&root)? && root.is_dir(),
                "refusing to use a linked or non-directory account root: {}",
                root.display()
            );
        }
        Err(e) => return Err(e.into()),
    }
    // Also on reuse: a root kept by `remove` or left by a failed first attempt may still
    // carry an inherited ACL.
    crate::net::permissions::restrict_private(&root, true)?;
    for tool in TOOL_DIRS {
        std::fs::create_dir_all(root.join(tool))?;
    }
    let seed = root.join("codex").join("config.toml");
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&seed)
    {
        Ok(mut file) => {
            use std::io::Write;
            file.write_all(CODEX_SEED.as_bytes())?;
            file.sync_all()?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    Ok(root)
}

/// Delete the account's data root. `Ok(false)` when there was nothing to delete. A linked
/// root is refused rather than followed.
pub(crate) fn purge_data(home: &Path, name: &str) -> anyhow::Result<bool> {
    anyhow::ensure!(valid_name(name), "invalid account name");
    let root = root_in(home, name);
    let accounts = root.parent().expect("account root has a parent");
    match linked(accounts) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
        Ok(true) => anyhow::bail!(
            "refusing to delete through a linked accounts directory: {}",
            accounts.display()
        ),
        Ok(false) => {}
    }
    match linked(&root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
        Ok(true) => anyhow::bail!(
            "refusing to delete a linked account directory: {}",
            root.display()
        ),
        Ok(false) => {}
    }
    std::fs::remove_dir_all(&root)?;
    Ok(true)
}

/// The account a create request names explicitly. A split without `--account` inherits, so
/// there is nothing to compare.
fn requested(request: &crate::api::Request) -> Option<&str> {
    use crate::workspace::Request as W;
    match request {
        crate::api::Request::PaneSplit { account, .. }
        | crate::api::Request::Workspace(W::WorkspaceCreate { account, .. })
        | crate::api::Request::Workspace(W::TabCreate { account, .. }) => account.as_deref(),
        _ => None,
    }
}

/// A hub built before accounts ignores the unknown `account` field and creates the pane with
/// the default login. Compare the created pane's reported account with the requested one and
/// fail loudly, naming the pane that now exists.
pub(crate) fn verify_created(
    request: &crate::api::Request,
    reply: &serde_json::Value,
) -> Result<(), ApiError> {
    let Some(name) = requested(request) else {
        return Ok(());
    };
    let pane = if let Some(pane) = reply.get("pane") {
        Some(pane)
    } else {
        let tab = reply
            .get("tab")
            .or_else(|| reply.pointer("/workspace/tabs/0"));
        tab.and_then(|tab| {
            let active = tab.get("active_pane")?;
            tab.get("panes")?
                .as_array()?
                .iter()
                .find(|pane| pane.get("pane_id") == Some(active))
        })
    };
    let id = pane
        .and_then(|pane| pane.get("pane_id"))
        .and_then(serde_json::Value::as_str);
    match (pane.and_then(|pane| pane.get("account")), id) {
        (Some(serde_json::Value::String(got)), _) if got == name => Ok(()),
        (_, Some(id)) => Err(ApiError::new(
            "account_unsupported",
            format!(
                "the hub does not support accounts (it is older than this CLI): pane {id} was created anyway and is using the default login, not account {name}. Close it (crewdesk-hub pane close {id}) and update the hub."
            ),
        )),
        (_, None) => Err(ApiError::new(
            "account_unsupported",
            format!(
                "cannot confirm that the new pane uses account {name}; the hub may be older than this CLI, in which case a pane was created with the default login"
            ),
        )),
    }
}

/// Pane ids in a `pane list` reply whose pane uses account `name`.
pub(crate) fn panes_using(list: &serde_json::Value, name: &str) -> Vec<String> {
    list.get("panes")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|pane| pane.get("account").and_then(serde_json::Value::as_str) == Some(name))
        .filter_map(|pane| pane.get("pane_id").and_then(serde_json::Value::as_str))
        .map(str::to_owned)
        .collect()
}
