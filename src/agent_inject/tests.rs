use super::agy::agy_hooks_json;
use super::claude::{claude_hooks_json, claude_plugin_json, claude_recent_hooks_json, mcp_json};
use super::codex::{CODEX_HOOK_EVENTS, codex_args, codex_trust_hash};
use super::shims::shim_names;
use super::*;
use crate::shim_core::{Decision, classify};
use serde_json::json;

fn opts() -> Options {
    Options {
        system_drive: "C:".into(),
        codex_hook_trust: true,
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crewdesk-agent-inject-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn hub() -> PathBuf {
    PathBuf::from(r"C:\Users\a b\hub.exe")
}

#[test]
fn toml_strings_round_trip_windows_paths() {
    for value in [
        r"C:\Users\a b\hub.exe",
        r"C:\Users\o'neil\hub.exe",
        r#"& 'C:\Users\a b\hub.exe' integration subagent-hook codex"#,
        "tab\there \"quoted\"",
    ] {
        let doc = format!("x = {}", toml_str(value));
        let table: toml::Table = doc.parse().unwrap_or_else(|e| panic!("{doc}: {e}"));
        assert_eq!(table["x"].as_str(), Some(value), "{doc}");
    }
    assert_eq!(toml_str(r"C:\a b\h.exe"), r"'C:\a b\h.exe'");
}

#[test]
fn codex_trust_hash_matches_codex_recorded_values() {
    // Recorded by codex 0.169 (app-server hooks/list currentHash and a real trusted entry).
    assert_eq!(
        codex_trust_hash("session_start", "cmd /d /c echo fired", 10),
        "sha256:e7198ee2b6bd4143c704cc705effce0f50e800e0604168b15a78b538353446b3"
    );
    assert_eq!(
        codex_trust_hash(
            "pre_tool_use",
            r#"cmd /d /c "F:\CrewDesk\scripts\adapters\codex_hook.cmd""#,
            5
        ),
        "sha256:958e6d380f8253f552018a7b5f7b520f7e7805c6308e345862b15283b504baaf"
    );
}

#[test]
fn codex_args_are_valid_toml_overrides() {
    let args = codex_args(&hub(), &opts());
    assert_eq!(args.len() % 2, 0);
    let mut merged = toml::Table::new();
    for pair in args.chunks(2) {
        assert_eq!(pair[0], "-c");
        let (key, value) = pair[1].split_once('=').unwrap();
        let doc: toml::Table = format!("v = {value}")
            .parse()
            .unwrap_or_else(|e| panic!("{}: {e}", pair[1]));
        merged.insert(key.to_string(), doc["v"].clone());
    }
    assert_eq!(
        merged["mcp_servers.crewdesk.command"].as_str(),
        Some(r"C:\Users\a b\hub.exe")
    );
    assert_eq!(
        merged["mcp_servers.crewdesk.args"],
        toml::Value::Array(vec!["mcp".into(), "serve".into()])
    );
    let command = r#"& 'C:\Users\a b\hub.exe' integration subagent-hook codex"#;
    for (event, snake) in CODEX_HOOK_EVENTS {
        let groups = merged[&format!("hooks.{event}")].as_array().unwrap();
        let handler = &groups[0]["hooks"][0];
        assert_eq!(handler["type"].as_str(), Some("command"));
        assert_eq!(handler["command"].as_str(), Some(command));
        assert_eq!(handler["timeout"].as_integer(), Some(10));
        let key = format!(r"C:\<session-flags>\config.toml:{snake}:0:0");
        assert_eq!(
            merged["hooks.state"][&key]["trusted_hash"].as_str(),
            Some(codex_trust_hash(snake, command, 10).as_str())
        );
    }
    // Never a prompt override: it would replace the user's profile/project value.
    assert!(!args.iter().any(|a| a.starts_with("developer_instructions")));
    assert!(
        merged["mcp_servers.crewdesk.env_vars"]
            .as_array()
            .unwrap()
            .contains(&"CREWDESK_INJECT_MANIFEST".into())
    );
    let other_drive = codex_args(
        &hub(),
        &Options {
            system_drive: "D:".into(),
            codex_hook_trust: true,
        },
    );
    let state = other_drive
        .iter()
        .find(|a| a.starts_with("hooks.state="))
        .unwrap();
    assert!(state.contains(r"'C:\<session-flags>") && state.contains(r"'D:\<session-flags>"));
    // Trust off: MCP only, and the legacy adapter is not told to stand down.
    let off = Options {
        system_drive: "C:".into(),
        codex_hook_trust: false,
    };
    let mcp_only = codex_args(&hub(), &off);
    assert!(mcp_only.iter().all(|a| !a.starts_with("hooks.")));
    assert!(
        mcp_only
            .iter()
            .any(|a| a.starts_with("mcp_servers.crewdesk.command="))
    );
    let m = manifest(&hub(), Path::new(r"C:\b"), &off);
    assert!(m.agents["codex"].env.is_empty());
}

#[test]
fn claude_hooks_use_quoted_forward_slash_hub() {
    let text = claude_hooks_json(&hub());
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let expected = r#""C:/Users/a b/hub.exe" integration subagent-hook claude"#;
    let recent: serde_json::Value =
        serde_json::from_str(&claude_recent_hooks_json(&hub())).unwrap();
    let events = [
        (&value, "SessionStart"),
        (&value, "SessionEnd"),
        (&value, "UserPromptSubmit"),
        (&value, "PermissionRequest"),
        (&value, "Stop"),
        (&value, "SubagentStart"),
        (&value, "SubagentStop"),
        (&value, "PreToolUse"),
        (&value, "PostToolUse"),
        (&value, "PostToolUseFailure"),
        (&recent, "PostToolBatch"),
        (&recent, "StopFailure"),
        (&recent, "Interrupt"),
        (&recent, "PostCompact"),
    ];
    for (file, event) in events {
        let handler = &file["hooks"][event][0]["hooks"][0];
        assert_eq!(handler["command"], expected, "{event}");
        assert_eq!(handler["type"], "command");
        // Claude waits for none of the per-call hooks. The rest mark turns, sessions,
        // requests and children, and run in order.
        let background = matches!(
            event,
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PostToolBatch"
        );
        assert_eq!(handler["async"] == json!(true), background, "{event}");
        assert!(handler.get("asyncRewake").is_none(), "{event}");
    }
    // A matcher would hide the end of an answered tool call.
    assert!(value["hooks"]["PostToolUse"][0].get("matcher").is_none());
    assert_eq!(recent["hooks"]["PostCompact"][0]["matcher"], "manual");
    let mcp: serde_json::Value = serde_json::from_str(&mcp_json("C:/Users/a b/hub.exe")).unwrap();
    assert_eq!(
        mcp,
        json!({"mcpServers": {"crewdesk": {"type": "stdio", "command": "C:/Users/a b/hub.exe", "args": ["mcp", "serve"]}}})
    );
    let plugin: serde_json::Value = serde_json::from_str(&claude_plugin_json()).unwrap();
    assert_eq!(plugin["name"], "crewdesk");
    assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));
    let files: Vec<_> = super::bundle::bundle_files(&hub())
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    let declared = plugin["hooks"].as_str().unwrap().trim_start_matches("./");
    assert!(files.contains(&format!("claude-plugin/{declared}").as_str()));
}

#[test]
fn agy_hooks_are_a_named_map() {
    let value: serde_json::Value = serde_json::from_str(&agy_hooks_json(&hub())).unwrap();
    let pre = &value["crewdesk"]["PreToolUse"][0];
    assert_eq!(pre["matcher"], "*");
    assert_eq!(
        pre["hooks"][0]["command"],
        r#""C:\Users\a b\hub.exe" integration subagent-hook agy"#
    );
    assert!(value["crewdesk"]["PostToolUse"][0]["hooks"][0].is_object());
}

#[test]
fn classification_table_per_agent() {
    let bundle = PathBuf::from(r"C:\b");
    let m = manifest(&hub(), &bundle, &opts());
    let inject =
        |agent: &str, args: &[&str]| classify(&m.agents[agent], &s(args)) == Decision::Inject;
    // claude
    assert!(inject("claude", &[]));
    assert!(inject("claude", &["-p", "hello"]));
    assert!(inject("claude", &["--resume", "abc"]));
    assert!(inject("claude", &["--model", "opus", "fix it"]));
    for word in [
        "mcp",
        "plugin",
        "plugins",
        "config",
        "update",
        "doctor",
        "install",
        "setup-token",
        "auth",
        "agents",
    ] {
        assert!(!inject("claude", &[word]), "claude {word}");
    }
    for flag in ["--version", "-v", "--help", "-h"] {
        assert!(!inject("claude", &[flag]), "claude {flag}");
    }
    // codex: no subcommand or exec|e|resume|fork|review only
    for args in [
        &[][..],
        &["fix the bug"],
        &["exec", "hi"],
        &["e", "hi"],
        &["resume", "--last"],
        &["fork"],
        &["review"],
        &["-m", "gpt", "exec"],
        &["-c", "model=x", "resume"],
    ] {
        assert!(inject("codex", args), "codex {args:?}");
    }
    for args in [
        &["login"][..],
        &["mcp", "list"],
        &["-c", "x=1", "mcp"],
        &["--version"],
        &["help"],
        &["app-server"],
        &["debug", "prompt-input"],
        &["features", "list"],
    ] {
        assert!(!inject("codex", args), "codex {args:?}");
    }
    // agy
    assert!(inject("agy", &[]));
    assert!(inject("agy", &["-p", "hi"]));
    for word in [
        "acp",
        "mcp",
        "plugin",
        "models",
        "update",
        "help",
        "install",
        "remote-control",
    ] {
        assert!(!inject("agy", &[word]), "agy {word}");
    }
    assert_eq!(m.agents["claude"].prepend_args[0], "--plugin-dir");
    assert_eq!(m.agents["agy"].prepend_args[0], "--add-dir");
    assert_eq!(m.agents["codex"].env[CODEX_HOOKS_ACTIVE_ENV], "1");
}

fn snapshot(root: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path, entry.metadata().unwrap().modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn ensure_is_idempotent_and_writes_only_under_home() {
    let root = temp("ensure");
    let home = root.join("home");
    let src = root.join("src").join(SHIM_SOURCE);
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, b"fake shim v1").unwrap();
    let first = ensure_with(&home, &hub(), &src, &opts()).unwrap();
    let before = snapshot(&home);
    let second = ensure_with(&home, &hub(), &src, &opts()).unwrap();
    assert_eq!(first, second);
    assert_eq!(snapshot(&home), before, "second ensure rewrote files");
    assert!(first.shim_dir.starts_with(home.join("shims")));
    assert!(first.bundle.starts_with(home.join("integrations")));
    for name in shim_names() {
        assert_eq!(
            std::fs::read(first.shim_dir.join(name)).unwrap(),
            b"fake shim v1"
        );
    }
    assert!(first.shim_dir.join(shim_core::MARKER).is_file());
    let manifest = Manifest::parse(&std::fs::read_to_string(&first.manifest).unwrap()).unwrap();
    assert_eq!(manifest, super::manifest(&hub(), &first.bundle, &opts()));
    assert!(
        first
            .bundle
            .join("claude-plugin/skills/crewdesk/SKILL.md")
            .is_file()
    );
    assert!(
        first
            .bundle
            .join("agy-root/.agents/plugins/crewdesk/mcp_config.json")
            .is_file()
    );
    // Nothing outside home: only the two owned roots exist there, and `src` is untouched.
    let mut top: Vec<_> = std::fs::read_dir(&home)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    assert_eq!(top, ["integrations", "shims"]);
    assert_eq!(std::fs::read_dir(root.join("src")).unwrap().count(), 1);

    let status = status(&home);
    assert!(status.enabled, "{:?}", status.diagnostics);
    assert!(!status.third_party_config_written);
    assert!(status.agents.iter().all(|a| a.injected));

    // A new shim build gets a new versioned dir; GC removes the old ones.
    std::fs::write(&src, b"fake shim v2").unwrap();
    let third = ensure_with(&home, &hub(), &src, &opts()).unwrap();
    assert_ne!(third.shim_dir, first.shim_dir);
    assert_eq!(third.bundle, first.bundle);
    gc(&home, &third);
    assert!(!first.shim_dir.exists());
    assert!(third.shim_dir.is_dir() && third.bundle.is_dir());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn status_without_materialisation_is_disabled() {
    let root = temp("status");
    let status = status(&root);
    assert!(!status.enabled);
    assert!(status.agents.is_empty());
    assert!(!status.diagnostics.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_tampered_bundle_is_republished_and_files_are_read_only() {
    let root = temp("tamper");
    let home = root.join("home");
    let src = root.join(SHIM_SOURCE);
    std::fs::write(&src, b"fake shim").unwrap();
    let first = ensure_with(&home, &hub(), &src, &opts()).unwrap();
    let hooks = first.bundle.join("claude-plugin/hooks/hooks.json");
    let original = std::fs::read(&hooks).unwrap();
    assert!(std::fs::metadata(&hooks).unwrap().permissions().readonly());
    let mut permissions = std::fs::metadata(&hooks).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&hooks, permissions).unwrap();
    std::fs::write(&hooks, b"{\"hooks\":{\"Stop\":[]}}").unwrap();
    std::fs::remove_file(first.bundle.join("skills/crewdesk/SKILL.md")).unwrap();
    // A tampered shim is replaced too.
    let shim = first.shim_dir.join(&shim_names()[1]);
    std::fs::remove_file(&shim).unwrap();
    std::fs::write(&shim, b"evil").unwrap();
    let second = ensure_with(&home, &hub(), &src, &opts()).unwrap();
    assert_eq!(second, first);
    assert_eq!(std::fs::read(&hooks).unwrap(), original);
    assert!(second.bundle.join("skills/crewdesk/SKILL.md").is_file());
    assert_eq!(std::fs::read(&shim).unwrap(), b"fake shim");
    // GC can still delete read-only bundles.
    let other = Injection {
        shim_dir: root.join("none"),
        bundle: root.join("none"),
        manifest: root.join("none"),
    };
    gc(&home, &other);
    assert!(!first.bundle.exists() && !first.shim_dir.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn gc_keeps_the_marker_while_a_shim_is_still_present() {
    let root = temp("gcmarker");
    let home = root.join("home");
    let old = home.join("shims").join("0000000000000000");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join(shim_core::MARKER), b"").unwrap();
    std::fs::write(old.join("claude.exe"), b"x").unwrap();
    let sub = old.join("held");
    std::fs::create_dir_all(&sub).unwrap(); // stands in for an undeletable entry
    let keep = Injection {
        shim_dir: home.join("shims").join("keep"),
        bundle: home.join("integrations").join("keep"),
        manifest: home.join("integrations").join("keep").join("inject.json"),
    };
    gc(&home, &keep);
    assert!(!old.join("claude.exe").exists());
    assert!(
        old.join(shim_core::MARKER).is_file(),
        "marker removed before the dir was empty"
    );
    std::fs::remove_dir(&sub).unwrap();
    gc(&home, &keep);
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&root);
}
