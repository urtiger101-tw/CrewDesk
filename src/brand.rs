//! CrewDesk namespace, private data paths and packaged child boundary.
use crate::api::ApiError;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

fn env_name(suffix: &str) -> String {
    if suffix.is_empty() {
        "CREWDESK".into()
    } else {
        format!("CREWDESK_{suffix}")
    }
}

pub fn env_os(suffix: &str) -> Option<OsString> {
    std::env::var_os(env_name(suffix))
}

pub fn env_var(suffix: &str) -> Result<String, std::env::VarError> {
    env_os(suffix)
        .ok_or(std::env::VarError::NotPresent)?
        .into_string()
        .map_err(std::env::VarError::NotUnicode)
}

/// Original product controls cannot override the child guard.
pub fn is_legacy_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == "CREW"
        || upper.starts_with("CREW_")
        || upper == "TMUXLIKE"
        || upper.starts_with("TMUXLIKE_")
}

pub(crate) struct RuntimePaths {
    pub home: PathBuf,
    pub config: PathBuf,
    pub state: PathBuf,
    pub plugin_home: PathBuf,
    pub inbox: PathBuf,
    pub machines: PathBuf,
    pub log: Option<PathBuf>,
    #[cfg(windows)]
    pub clipboard: PathBuf,
    protected: Vec<PathBuf>,
    #[cfg(test)]
    test_package_bin: Option<PathBuf>,
}

/// Resolve an existing ancestor even when the requested output file does not exist yet.
fn resolved_absolute(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
        return Err("must be an absolute path without parent traversal".into());
    }
    let mut ancestor = path;
    let mut missing = Vec::new();
    loop {
        match std::fs::canonicalize(ancestor) {
            Ok(mut resolved) => {
                for part in missing.iter().rev() {
                    resolved.push(part);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(
                    ancestor
                        .file_name()
                        .ok_or_else(|| error.to_string())?
                        .to_os_string(),
                );
                ancestor = ancestor.parent().ok_or_else(|| error.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn within(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|expected| {
        parts.next().is_some_and(|actual| {
            if cfg!(windows) {
                actual
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&expected.as_os_str().to_string_lossy())
            } else {
                actual == expected
            }
        })
    })
}

fn validated_path(path: &Path, name: &str, protected: &[PathBuf]) -> Result<PathBuf, String> {
    let resolved = resolved_absolute(path).map_err(|error| format!("{name}: {error}"))?;
    if protected.iter().any(|root| within(&resolved, root)) {
        return Err(format!(
            "{name} identifies protected original Crew data or executables"
        ));
    }
    Ok(resolved)
}

impl RuntimePaths {
    fn resolve(
        roaming: &Path,
        protected: &[PathBuf],
        socket: &str,
        lookup: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, String> {
        let home = validated_path(
            &lookup("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| roaming.join("crewdesk")),
            "CREWDESK_HOME",
            protected,
        )?;
        let override_path = |suffix: &str| -> Result<Option<PathBuf>, String> {
            lookup(suffix)
                .map(|path| validated_path(Path::new(&path), &env_name(suffix), protected))
                .transpose()
        };
        let product_path = |suffix: &str, default: PathBuf| -> Result<PathBuf, String> {
            match override_path(suffix)? {
                Some(path) => Ok(path),
                None => validated_path(&default, &env_name(suffix), protected),
            }
        };
        let config = product_path("CONFIG", home.join("config.toml"))?;
        let plugin_home = product_path("PLUGIN_HOME", home.join("plugins"))?;
        let machines = product_path("MACHINES", home.join("machines.json"))?;
        let state = product_path("STATE", home.join(format!("state-{socket}.json")))?;
        let inbox = product_path(
            "INBOX_STORE",
            home.join("inbox").join(format!("{socket}.json")),
        )?;
        #[cfg(windows)]
        let clipboard = validated_path(&home.join("clipboard"), "CrewDesk clipboard", protected)?;
        Ok(Self {
            home,
            config,
            plugin_home,
            machines,
            state,
            inbox,
            #[cfg(windows)]
            clipboard,
            protected: protected.to_vec(),
            log: override_path("LOG")?,
            #[cfg(test)]
            test_package_bin: override_path("TEST_PACKAGE_BIN")?,
        })
    }
}

/// Cache the validated boundary once; internal callers receive paths, never raw overrides.
pub(crate) fn paths() -> Result<&'static RuntimePaths, ApiError> {
    static PATHS: OnceLock<Result<RuntimePaths, String>> = OnceLock::new();
    PATHS
        .get_or_init(|| {
            let roaming =
                dirs::config_dir().ok_or("cannot locate roaming configuration directory")?;
            let mut protected = Vec::new();
            for root in [
                Some(roaming.join("crew")),
                Some(roaming.join("tmuxlike")),
                dirs::data_local_dir().map(|p| p.join("crew")),
                dirs::data_local_dir().map(|p| p.join("tmuxlike")),
            ]
            .into_iter()
            .flatten()
            {
                protected.push(resolved_absolute(&root)?);
            }
            #[cfg(windows)]
            protected.push(resolved_absolute(Path::new("D:/Crew/target/releases"))?);
            let socket = crate::ipc::base_name();
            crate::ipc::validate_base_name(&socket).map_err(|error| error.to_string())?;
            RuntimePaths::resolve(&roaming, &protected, &socket, env_os)
        })
        .as_ref()
        .map_err(|error| ApiError::invalid(error.clone()))
}

/// Validate a new explicit file boundary such as source-file; internal paths stay typed.
pub(crate) fn external_path(path: &Path) -> Result<PathBuf, ApiError> {
    let absolute =
        std::path::absolute(path).map_err(|error| ApiError::invalid(error.to_string()))?;
    validated_path(&absolute, "CrewDesk path", &paths()?.protected).map_err(ApiError::invalid)
}

/// Never execute the GUI as a daemon or search PATH for an original Crew binary.
pub(crate) fn cli_executable() -> anyhow::Result<PathBuf> {
    let current = std::env::current_exe()?;
    let bin = current
        .parent()
        .ok_or_else(|| anyhow::anyhow!("executable has no package directory"))?
        .to_owned();
    #[cfg(test)]
    let bin = paths()?.test_package_bin.clone().unwrap_or(bin);
    let bin = bin.canonicalize()?;
    let candidate = bin.join(if cfg!(windows) {
        "crewdesk-cli.exe"
    } else {
        "crewdesk-cli"
    });
    let cli = candidate.canonicalize().map_err(|e| {
        anyhow::anyhow!("missing packaged CrewDesk CLI {}: {e}", candidate.display())
    })?;
    anyhow::ensure!(
        cli.is_file()
            && cli.parent() == Some(bin.as_path())
            && cli.file_name() == candidate.file_name(),
        "CrewDesk CLI must be a regular packaged sibling"
    );
    let guard = bin.join(if cfg!(windows) { "crew.exe" } else { "crew" });
    let resolved_guard = guard.canonicalize().map_err(|e| {
        anyhow::anyhow!(
            "missing packaged compatibility guard {}: {e}",
            guard.display()
        )
    })?;
    anyhow::ensure!(
        resolved_guard.is_file()
            && resolved_guard.parent() == Some(bin.as_path())
            && resolved_guard.file_name() == guard.file_name(),
        "CrewDesk compatibility guard must be a regular packaged sibling"
    );
    #[cfg(windows)]
    anyhow::ensure!(
        !within(
            &cli,
            &resolved_absolute(Path::new("D:/Crew/target/releases")).map_err(anyhow::Error::msg)?
        ),
        "original Crew executable directory is protected"
    );
    Ok(cli)
}

pub(crate) fn child_path(base: Option<&OsStr>) -> anyhow::Result<OsString> {
    let cli = cli_executable()?;
    let bin = cli
        .parent()
        .ok_or_else(|| anyhow::anyhow!("CLI has no package directory"))?;
    let bin = crate::process_path::for_child(bin)?;
    let inherited = base
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|path| {
            if cfg!(windows) {
                !path
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&bin.as_os_str().to_string_lossy())
            } else {
                path != &bin
            }
        });
    Ok(std::env::join_paths(
        std::iter::once(bin.clone()).chain(inherited),
    )?)
}

/// Apply last, including after env_clear or caller overrides. The sole CREW_* export is the
/// reserved namespace consumed by an explicitly invoked legacy CLI.
pub(crate) fn configure_child(command: &mut std::process::Command) -> anyhow::Result<()> {
    let paths = paths()?;
    crate::ipc::validate_base_name(&crate::ipc::base_name())?;
    let explicit: Vec<_> = command
        .get_envs()
        .map(|(k, v)| (k.to_owned(), v.map(OsStr::to_owned)))
        .collect();
    let path = explicit
        .iter()
        .rev()
        .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| std::env::var_os("PATH"));
    for (key, _) in
        std::env::vars_os().chain(explicit.iter().map(|(k, _)| (k.clone(), OsString::new())))
    {
        if key.to_str().is_some_and(is_legacy_env_name) {
            command.env_remove(key);
        }
    }
    command
        .env("PATH", child_path(path.as_deref())?)
        .env("CREW_SOCKET", crate::ipc::guard_base_name())
        .env("CREWDESK_SOCKET", crate::ipc::base_name())
        .env("CREWDESK_HOME", &paths.home);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_names_are_crewdesk_only() {
        assert_eq!(env_name(""), "CREWDESK");
        assert_eq!(env_name("SOCKET"), "CREWDESK_SOCKET");
        for name in ["CREW", "crew_socket", "TMUXLIKE", "tmuxlike_STATE"] {
            assert!(is_legacy_env_name(name));
        }
        for name in ["CREWDESK", "CREWDESK_SOCKET", "CREWX", "PATH"] {
            assert!(!is_legacy_env_name(name));
        }
    }

    #[test]
    fn private_roots_ignore_original_environment_and_reject_aliases() {
        let root = std::env::temp_dir().join(format!("crewdesk-paths-{}", std::process::id()));
        let original = root.join("original");
        std::fs::create_dir_all(&original).unwrap();
        let protected = [original.canonicalize().unwrap()];
        let paths = RuntimePaths::resolve(&root, &protected, "crewdesk-private.sock", |key| {
            (key == "HOME").then(|| root.join("private").into_os_string())
        })
        .unwrap();
        assert_eq!(paths.config, paths.home.join("config.toml"));
        assert_eq!(paths.plugin_home, paths.home.join("plugins"));
        assert_eq!(paths.machines, paths.home.join("machines.json"));
        assert!(
            validated_path(
                &original.join("new/state.json"),
                "CREWDESK_STATE",
                &protected
            )
            .is_err()
        );
        assert!(validated_path(Path::new("relative"), "CREWDESK_HOME", &protected).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&original, root.join("alias")).unwrap();
            assert!(validated_path(&root.join("alias/new"), "CREWDESK_HOME", &protected).is_err());
        }
        #[cfg(windows)]
        {
            let alias = root.join("alias");
            let output = std::process::Command::new("cmd.exe")
                .args(["/D", "/C", "mklink", "/J"])
                .arg(&alias)
                .arg(&original)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(validated_path(&alias.join("new"), "CREWDESK_HOME", &protected).is_err());
            std::fs::remove_dir(alias).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn child_boundary_reinstalls_guard_after_environment_clear_and_overrides() {
        let mut command = std::process::Command::new("synthetic-not-executed");
        command
            .env_clear()
            .env("PATH", "")
            .env("CREW_SOCKET", "crew-fake-original.sock")
            .env("crew_state", "fake-original")
            .env("TMUXLIKE_SOCKET", "tmuxlike-fake-original.sock")
            .env("CREWDESK_SOCKET", "crew-fake-original.sock");
        configure_child(&mut command).unwrap();
        let env: std::collections::BTreeMap<_, _> = command
            .get_envs()
            .filter_map(|(k, v)| v.map(|v| (k.to_string_lossy().into_owned(), v.to_owned())))
            .collect();
        assert_eq!(
            env["CREW_SOCKET"],
            OsString::from(crate::ipc::guard_base_name())
        );
        assert_eq!(
            env["CREWDESK_SOCKET"],
            OsString::from(crate::ipc::base_name())
        );
        assert!(!env.contains_key("crew_state") && !env.contains_key("TMUXLIKE_SOCKET"));
        let first = std::env::split_paths(&env["PATH"]).next().unwrap();
        assert_eq!(
            first.canonicalize().unwrap(),
            cli_executable().unwrap().parent().unwrap()
        );
    }
}
