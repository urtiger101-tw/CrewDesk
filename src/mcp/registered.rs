//! Read-only detection of whether Claude Code or Codex is set up to start CrewDesk's MCP server.
//! Used by `crewdesk-hub doctor` (check `mcp_registered`). Nothing here ever writes a file.
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where the agent clients keep their configuration. Tests build their own.
#[derive(Debug, Default, Clone)]
pub(crate) struct Locations {
    pub(crate) home: Option<PathBuf>,
    pub(crate) codex_home: Option<PathBuf>,
    pub(crate) claude_config_dir: Option<PathBuf>,
}

impl Locations {
    /// `USERPROFILE` on Windows (`HOME` elsewhere), then the OS home directory; `CODEX_HOME` and `CLAUDE_CONFIG_DIR` overrides.
    pub(crate) fn from_env() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self {
            // Node-based clients read USERPROFILE on Windows and HOME elsewhere.
            home: if cfg!(windows) {
                var("USERPROFILE")
            } else {
                var("HOME")
            }
            .or_else(dirs::home_dir),
            codex_home: var("CODEX_HOME"),
            claude_config_dir: var("CLAUDE_CONFIG_DIR"),
        }
    }

    fn claude_file(&self) -> Option<PathBuf> {
        match (&self.claude_config_dir, &self.home) {
            (Some(dir), _) => Some(dir.join(".claude.json")),
            (None, Some(home)) => Some(home.join(".claude.json")),
            _ => None,
        }
    }

    fn codex_file(&self) -> Option<PathBuf> {
        match (&self.codex_home, &self.home) {
            (Some(dir), _) => Some(dir.join("config.toml")),
            (None, Some(home)) => Some(home.join(".codex").join("config.toml")),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Detection {
    /// At least one client config names the server; `places` says where.
    Registered { places: Vec<String> },
    /// Config files exist, but none registers CrewDesk.
    Missing {
        claude: bool,
        codex: bool,
        checked: Vec<String>,
        unreadable: Vec<String>,
    },
    /// No client config file was found (or none could be read).
    NoConfig { unreadable: Vec<String> },
}

/// Whether a server entry is CrewDesk's own: named `crewdesk`, or `crewdesk-hub ... mcp serve`.
fn is_crewdesk(name: &str, command: Option<&str>, args: &[String]) -> bool {
    if name.eq_ignore_ascii_case("crewdesk") {
        return true;
    }
    let Some(command) = command else {
        return false;
    };
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let lower = file.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    stem == "crewdesk-hub" && args.iter().any(|a| a == "mcp") && args.iter().any(|a| a == "serve")
}

fn json_servers_match(servers: &Value) -> bool {
    servers.as_object().is_some_and(|map| {
        map.iter().any(|(name, entry)| {
            let args: Vec<String> = entry["args"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            is_crewdesk(name, entry["command"].as_str(), &args)
        })
    })
}

/// `mcpServers` at the top level or under any `projects.<path>` of a `.claude.json`.
pub(crate) fn claude_json_registers(text: &str) -> Result<bool, String> {
    // Never echo the parser's message: it can quote a source line that holds a secret.
    let root: Value = serde_json::from_str(text)
        .map_err(|e| format!("parse error at line {} column {}", e.line(), e.column()))?;
    if json_servers_match(&root["mcpServers"]) {
        return Ok(true);
    }
    Ok(root["projects"].as_object().is_some_and(|projects| {
        projects
            .values()
            .any(|p| json_servers_match(&p["mcpServers"]))
    }))
}

/// `[mcp_servers.*]` tables of a Codex `config.toml`.
pub(crate) fn codex_toml_registers(text: &str) -> Result<bool, String> {
    let root: toml::Table = toml::from_str(text).map_err(|e| {
        let start = e.span().map_or(0, |s| s.start).min(text.len());
        let before = text.as_bytes().get(..start).unwrap_or_default();
        let line = before.iter().filter(|b| **b == b'\n').count() + 1;
        let column = before.iter().rev().take_while(|b| **b != b'\n').count() + 1;
        format!("parse error at line {line} column {column}")
    })?;
    Ok(root
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .is_some_and(|servers| {
            servers.iter().any(|(name, entry)| {
                if entry.get("enabled").and_then(toml::Value::as_bool) == Some(false) {
                    return false; // a disabled server does not start
                }
                let args: Vec<String> = entry
                    .get("args")
                    .and_then(toml::Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                is_crewdesk(
                    name,
                    entry.get("command").and_then(toml::Value::as_str),
                    &args,
                )
            })
        }))
}

const MAX_CONFIG_BYTES: u64 = 64 * 1024 * 1024;

fn inspect(
    path: &Path,
    label: &str,
    parse: fn(&str) -> Result<bool, String>,
    found: &mut Vec<String>,
    checked: &mut Vec<String>,
    unreadable: &mut Vec<String>,
) -> bool {
    let meta = match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false, // the normal case
        Err(_) => {
            unreadable.push(format!("{}: cannot be read", path.display()));
            return false;
        }
    };
    if meta.len() > MAX_CONFIG_BYTES {
        unreadable.push(format!(
            "{}: too large to inspect (over 64 MiB)",
            path.display()
        ));
        return false;
    }
    let text = match std::fs::read(path).map(String::from_utf8) {
        Ok(Ok(text)) => text,
        Ok(Err(_)) => {
            unreadable.push(format!("{}: not valid UTF-8", path.display()));
            return false;
        }
        Err(_) => {
            unreadable.push(format!("{}: cannot be read", path.display()));
            return false;
        }
    };
    match parse(&text) {
        Ok(registered) => {
            let place = format!("{label} ({})", path.display());
            if registered {
                found.push(place);
            } else {
                checked.push(place);
            }
            true
        }
        Err(error) => {
            unreadable.push(format!("{}: {error}", path.display()));
            false
        }
    }
}

pub(crate) fn detect(locations: &Locations) -> Detection {
    let (mut found, mut checked, mut unreadable) = (Vec::new(), Vec::new(), Vec::new());
    let claude = locations.claude_file().is_some_and(|p| {
        inspect(
            &p,
            "Claude Code",
            claude_json_registers,
            &mut found,
            &mut checked,
            &mut unreadable,
        )
    });
    let codex = locations.codex_file().is_some_and(|p| {
        inspect(
            &p,
            "Codex",
            codex_toml_registers,
            &mut found,
            &mut checked,
            &mut unreadable,
        )
    });
    if !found.is_empty() {
        Detection::Registered { places: found }
    } else if claude || codex {
        Detection::Missing {
            claude,
            codex,
            checked,
            unreadable,
        }
    } else {
        Detection::NoConfig { unreadable }
    }
}

/// The exact command or snippet that registers the server, copied from `mcp config`.
pub(crate) fn fix_hint(claude: bool, codex: bool, exe: &str) -> String {
    let mut parts = Vec::new();
    if claude || !codex {
        parts.push(format!("run: {}", super::config::claude_command(exe)));
    }
    if codex {
        parts.push(
            "for Codex run `crewdesk-hub mcp config --client codex` and append its output to your Codex config.toml"
                .to_string(),
        );
    }
    parts.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("crewdesk-reg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn claude_json_top_level_and_project_scopes() {
        assert_eq!(
            claude_json_registers(r#"{"mcpServers":{"crewdesk":{"command":"x"}}}"#),
            Ok(true)
        );
        let project = r#"{"projects":{"C:/p":{"mcpServers":{"hub":{"command":"C:\\Apps\\CrewDesk-Hub.exe","args":["mcp","serve"]}}}}}"#;
        assert_eq!(claude_json_registers(project), Ok(true));
        assert_eq!(
            claude_json_registers(r#"{"mcpServers":{"other":{"command":"node"}}}"#),
            Ok(false)
        );
        assert_eq!(
            claude_json_registers(
                r#"{"mcpServers":{"hub":{"command":"crewdesk-hub","args":["status"]}}}"#
            ),
            Ok(false)
        );
        assert_eq!(claude_json_registers("{}"), Ok(false));
        assert!(claude_json_registers("{nope").is_err());
    }

    #[test]
    fn codex_toml_tables() {
        assert_eq!(
            codex_toml_registers("[mcp_servers.crewdesk]\ncommand = \"x\"\n"),
            Ok(true)
        );
        assert_eq!(
            codex_toml_registers(
                "[mcp_servers.a]\ncommand = \"/bin/crewdesk-hub\"\nargs = [\"mcp\", \"serve\"]\n"
            ),
            Ok(true)
        );
        assert_eq!(
            codex_toml_registers("[mcp_servers.a]\ncommand = \"node\"\n"),
            Ok(false)
        );
        assert_eq!(codex_toml_registers("model = \"x\"\n"), Ok(false));
        assert!(codex_toml_registers("[[[").is_err());
    }

    #[test]
    fn detection_respects_overrides_and_never_writes() {
        let root = temp("detect");
        let claude_dir = root.join("claude");
        let codex_dir = root.join("codex");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::create_dir_all(&codex_dir).unwrap();
        let locations = Locations {
            home: Some(root.join("home")),
            codex_home: Some(codex_dir.clone()),
            claude_config_dir: Some(claude_dir.clone()),
        };
        assert_eq!(
            detect(&locations),
            Detection::NoConfig { unreadable: vec![] }
        );
        std::fs::write(claude_dir.join(".claude.json"), r#"{"mcpServers":{}}"#).unwrap();
        let Detection::Missing { claude, codex, .. } = detect(&locations) else {
            panic!("expected Missing");
        };
        assert!(claude && !codex);
        std::fs::write(
            codex_dir.join("config.toml"),
            "[mcp_servers.crewdesk]\ncommand = \"c\"\n",
        )
        .unwrap();
        let Detection::Registered { places } = detect(&locations) else {
            panic!("expected Registered");
        };
        assert!(places[0].starts_with("Codex"), "{places:?}");
        std::fs::write(claude_dir.join(".claude.json"), "garbage").unwrap();
        std::fs::remove_file(codex_dir.join("config.toml")).unwrap();
        let Detection::NoConfig { unreadable } = detect(&locations) else {
            panic!("expected NoConfig");
        };
        assert_eq!(unreadable.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_errors_never_quote_the_source_and_edge_cases() {
        let secret = "sk-SECRET-123";
        let error = claude_json_registers(&format!("{{\"token\": {secret}")).unwrap_err();
        assert!(
            !error.contains(secret) && error.starts_with("parse error at line"),
            "{error}"
        );
        let error = codex_toml_registers(&format!("a = 1\nkey = {secret}\n")).unwrap_err();
        assert!(
            !error.contains(secret) && error.contains("line 2"),
            "{error}"
        );
        assert_eq!(
            codex_toml_registers("[mcp_servers.crewdesk]\ncommand = \"c\"\nenabled = false\n"),
            Ok(false)
        );
        assert!(is_crewdesk(
            "h",
            Some("C:\\X\\CREWDESK-HUB.EXE"),
            &["mcp".into(), "serve".into()]
        ));
    }

    #[test]
    fn non_utf8_files_are_reported_unreadable() {
        let root = temp("utf8");
        std::fs::write(root.join(".claude.json"), [0xff, 0xfe, 0x00]).unwrap();
        let locations = Locations {
            home: None,
            codex_home: None,
            claude_config_dir: Some(root.clone()),
        };
        let Detection::NoConfig { unreadable } = detect(&locations) else {
            panic!("expected NoConfig");
        };
        assert!(unreadable[0].contains("not valid UTF-8"), "{unreadable:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hint_is_the_mcp_config_command() {
        let hint = fix_hint(true, false, "C:\\Program Files\\CrewDesk\\crewdesk-hub.exe");
        assert!(
            hint.starts_with("run: claude mcp add crewdesk -- "),
            "{hint}"
        );
        assert!(
            hint.contains("C:/Program Files/CrewDesk/crewdesk-hub.exe"),
            "{hint}"
        );
        assert!(fix_hint(false, true, "x").contains("--client codex"));
    }
}
