use super::*;
use std::fs;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "crewdesk-accounts-{}",
            crate::net::devices::random_hex::<16>().unwrap()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
    fn managed(&self) -> PathBuf {
        managed_path_in(&self.0)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(root) = fs::canonicalize(std::env::temp_dir())
            && self.0.parent() == Some(root.as_path())
            && self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("crewdesk-accounts-")
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn account(name: &str) -> Account {
    Account {
        name: name.into(),
        description: None,
    }
}

#[test]
fn names_follow_the_profile_rule_and_descriptions_are_bounded() {
    let longest = "a".repeat(32);
    let too_long = "a".repeat(33);
    for name in ["work", "a", "0", "work-2", "my_acct", longest.as_str()] {
        account(name).validate().unwrap();
    }
    for name in [
        "",
        "Work",
        "-work",
        "_work",
        "../x",
        "a/b",
        r"a\b",
        "a b",
        "a.b",
        "é",
        too_long.as_str(),
    ] {
        assert!(account(name).validate().is_err(), "{name:?} accepted");
        assert!(!valid_name(name));
    }
    let mut described = account("work");
    described.description = Some("x".repeat(160));
    described.validate().unwrap();
    described.description = Some("x".repeat(161));
    assert!(described.validate().is_err());
    described.description = Some("two\nlines".into());
    assert!(described.validate().is_err());
}

#[test]
fn env_is_derived_from_the_name_only() {
    let home = Path::new(if cfg!(windows) {
        r"C:\crew-home"
    } else {
        "/crew-home"
    });
    let env = env_for_in(home, "work");
    let root = home.join("accounts").join("work");
    let dir = |tool: &str| root.join(tool).to_string_lossy().into_owned();
    assert_eq!(
        env,
        BTreeMap::from([
            ("CLAUDE_CONFIG_DIR".to_owned(), dir("claude")),
            ("CODEX_HOME".to_owned(), dir("codex")),
            ("GH_CONFIG_DIR".to_owned(), dir("gh")),
            ("GEMINI_CLI_HOME".to_owned(), dir("gemini")),
            ("GCM_NAMESPACE".to_owned(), "crewdesk-work".to_owned()),
            ("CREWDESK_ACCOUNT".to_owned(), "work".to_owned()),
        ])
    );
    let other = env_for_in(home, "personal");
    for key in [
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "GH_CONFIG_DIR",
        "GEMINI_CLI_HOME",
    ] {
        assert_ne!(env[key], other[key]);
    }
    // Every value passes the pane env rules, and the marker is a reserved user key.
    crate::workspace::validate_env(&BTreeMap::from([(
        "CODEX_HOME".to_owned(),
        env["CODEX_HOME"].clone(),
    )]))
    .unwrap();
    assert!(
        crate::workspace::validate_env(&BTreeMap::from([(
            "CREWDESK_ACCOUNT".to_owned(),
            "x".to_owned()
        )]))
        .is_err()
    );
}

#[test]
fn managed_registry_round_trips_rejects_duplicates_and_preserves_invalid_files() {
    let fixture = Fixture::new();
    let path = fixture.managed();
    assert!(load_at(&path).unwrap().is_empty());
    edit_at(&path, |accounts| {
        accounts.push(Account {
            name: "work".into(),
            description: Some("Work seat".into()),
        });
        accounts.push(account("personal"));
        Ok(())
    })
    .unwrap();
    let loaded = load_at(&path).unwrap();
    assert_eq!(
        loaded.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
        ["work", "personal"]
    );
    assert_eq!(loaded[0].description.as_deref(), Some("Work seat"));
    let summary = summaries_at(&path).unwrap().to_string();
    assert!(summary.contains("\"work\"") && !summary.contains("root"));
    assert!(
        edit_at(&path, |accounts| {
            accounts.push(account("work"));
            Ok(())
        })
        .is_err()
    );
    edit_at(&path, |accounts| {
        accounts.retain(|a| a.name != "work");
        Ok(())
    })
    .unwrap();
    assert_eq!(load_at(&path).unwrap(), vec![account("personal")]);
    // An invalid file is reported, never rewritten.
    fs::write(&path, "accounts = [{ name = \"Bad Name\" }]\n").unwrap();
    assert!(load_at(&path).is_err());
    assert!(
        edit_at(&path, |accounts| {
            accounts.clear();
            Ok(())
        })
        .is_err()
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "accounts = [{ name = \"Bad Name\" }]\n"
    );
    fs::write(&path, "accounts = [{ name = \"x\", env = {} }]\n").unwrap();
    assert!(load_at(&path).is_err(), "unknown fields are rejected");
    fs::write(&path, vec![b'#'; crate::managed_toml::LIMIT + 1]).unwrap();
    assert!(load_at(&path).unwrap_err().message.contains("1 MiB"));
}

#[test]
fn unknown_or_unregistered_names_fail_with_the_add_command() {
    let fixture = Fixture::new();
    let error = resolve_in(&fixture.0, "work").unwrap_err();
    assert_eq!(error.code, "account_not_found");
    assert!(
        error.message.contains("crewdesk-hub account add work"),
        "{}",
        error.message
    );
    let error = resolve_in(&fixture.0, "../x").unwrap_err();
    assert_eq!(error.code, "account_not_found");
    assert!(!error.message.contains("add ../x"));
    edit_at(&fixture.managed(), |accounts| {
        accounts.push(account("work"));
        Ok(())
    })
    .unwrap();
    let env = resolve_in(&fixture.0, "work").unwrap();
    assert_eq!(env["CREWDESK_ACCOUNT"], "work");
    assert!(env["CODEX_HOME"].ends_with("codex"));
    assert!(!env["CODEX_HOME"].starts_with(r"\\?\"));
}

#[test]
fn data_dirs_are_created_and_the_codex_seed_never_overwrites() {
    let fixture = Fixture::new();
    let root = create_data_dirs(&fixture.0, "work").unwrap();
    assert_eq!(root, root_in(&fixture.0, "work"));
    for tool in TOOL_DIRS {
        assert!(root.join(tool).is_dir(), "{tool}");
    }
    let seed = root.join("codex").join("config.toml");
    assert_eq!(fs::read_to_string(&seed).unwrap(), CODEX_SEED);
    let parsed: toml::Value = toml::from_str(CODEX_SEED).unwrap();
    assert_eq!(parsed["cli_auth_credentials_store"].as_str(), Some("file"));
    // A user's own Codex config survives a repeated add.
    fs::write(&seed, "model = \"mine\"\n").unwrap();
    fs::write(root.join("claude").join(".credentials.json"), "{}").unwrap();
    create_data_dirs(&fixture.0, "work").unwrap();
    assert_eq!(fs::read_to_string(&seed).unwrap(), "model = \"mine\"\n");
    assert!(root.join("claude").join(".credentials.json").is_file());
    // An account created where the seed already exists keeps it as well.
    let other = root_in(&fixture.0, "other");
    fs::create_dir_all(other.join("codex")).unwrap();
    fs::write(other.join("codex").join("config.toml"), "keep = 1\n").unwrap();
    create_data_dirs(&fixture.0, "other").unwrap();
    assert_eq!(
        fs::read_to_string(other.join("codex").join("config.toml")).unwrap(),
        "keep = 1\n"
    );
    assert!(create_data_dirs(&fixture.0, "../escape").is_err());
}

#[test]
fn purge_deletes_only_the_named_account_root() {
    let fixture = Fixture::new();
    let work = create_data_dirs(&fixture.0, "work").unwrap();
    let personal = create_data_dirs(&fixture.0, "personal").unwrap();
    fs::write(work.join("codex").join("auth.json"), "{}").unwrap();
    assert!(purge_data(&fixture.0, "work").unwrap());
    assert!(!work.exists());
    assert!(personal.join("codex").is_dir());
    assert!(!purge_data(&fixture.0, "work").unwrap());
    assert!(purge_data(&fixture.0, "..").is_err());
}

#[cfg(unix)]
#[test]
fn purge_refuses_a_linked_root() {
    let fixture = Fixture::new();
    let outside = fixture.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep"), "x").unwrap();
    fs::create_dir_all(fixture.0.join("accounts")).unwrap();
    std::os::unix::fs::symlink(&outside, root_in(&fixture.0, "work")).unwrap();
    assert!(purge_data(&fixture.0, "work").is_err());
    assert!(outside.join("keep").is_file());
}

#[test]
fn live_pane_users_are_found_by_account_name() {
    let list = serde_json::json!({"panes": [
        {"pane_id": "p1", "account": "work"},
        {"pane_id": "p2", "account": null},
        {"pane_id": "p3"},
        {"pane_id": "p4", "account": "personal"},
        {"pane_id": "p5", "account": "work"},
    ]});
    assert_eq!(panes_using(&list, "work"), ["p1", "p5"]);
    assert!(panes_using(&list, "other").is_empty());
    assert!(panes_using(&serde_json::json!({}), "work").is_empty());
}

#[test]
fn windows_device_names_are_refused_everywhere() {
    for name in [
        "con", "prn", "aux", "nul", "com1", "com5", "com9", "lpt1", "lpt9",
    ] {
        assert!(!valid_name(name), "{name}");
        assert!(account(name).validate().is_err(), "{name}");
        // Profiles keep their own rule.
        assert!(crate::profile::valid_name(name), "{name}");
    }
    for name in [
        "com", "com0", "com10", "lpt", "lpt0", "console", "nul1", "auxx", "conn",
    ] {
        assert!(valid_name(name), "{name}");
    }
    let fixture = Fixture::new();
    fs::write(fixture.managed(), "[[accounts]]\nname = \"con\"\n").unwrap();
    assert!(load_at(&fixture.managed()).is_err());
    fs::remove_file(fixture.managed()).unwrap();
    assert!(
        edit_at(&fixture.managed(), |accounts| {
            accounts.push(account("aux"));
            Ok(())
        })
        .is_err()
    );
    assert!(!fixture.managed().exists());
    assert_eq!(
        resolve_in(&fixture.0, "nul").unwrap_err().code,
        "account_not_found"
    );
    assert!(create_data_dirs(&fixture.0, "con").is_err());
    assert!(purge_data(&fixture.0, "con").is_err());
}

#[test]
fn a_reused_account_root_is_made_private_again() {
    let fixture = Fixture::new();
    // A root left behind by an earlier attempt, with the ACL it inherited from its parent.
    let root = root_in(&fixture.0, "work");
    fs::create_dir_all(&root).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(crate::net::permissions::verify_private(&root, true).is_err());
    create_data_dirs(&fixture.0, "work").unwrap();
    crate::net::permissions::verify_private(&root, true).unwrap();
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}

#[cfg(windows)]
#[test]
fn purge_refuses_linked_roots_and_linked_accounts_directories() {
    let fixture = Fixture::new();
    let outside = fixture.0.join("outside");
    fs::create_dir_all(outside.join("work")).unwrap();
    fs::write(outside.join("work").join("keep"), "x").unwrap();
    // `accounts` itself is a junction to a directory outside CREWDESK_HOME.
    let plain = |p: &Path| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\?\"));
    junction(&plain(&fixture.0.join("accounts")), &plain(&outside));
    assert!(purge_data(&fixture.0, "work").is_err());
    assert!(outside.join("work").join("keep").is_file());
    assert!(create_data_dirs(&fixture.0, "work").is_err());
    // A junction as the account root is refused too.
    fs::remove_dir(fixture.0.join("accounts")).unwrap();
    fs::create_dir(fixture.0.join("accounts")).unwrap();
    junction(
        &plain(&root_in(&fixture.0, "work")),
        &plain(&outside.join("work")),
    );
    assert!(purge_data(&fixture.0, "work").is_err());
    assert!(outside.join("work").join("keep").is_file());
}

#[cfg(unix)]
#[test]
fn purge_refuses_a_linked_accounts_directory() {
    let fixture = Fixture::new();
    let outside = fixture.0.join("outside");
    fs::create_dir_all(outside.join("work")).unwrap();
    fs::write(outside.join("work").join("keep"), "x").unwrap();
    std::os::unix::fs::symlink(&outside, fixture.0.join("accounts")).unwrap();
    assert!(purge_data(&fixture.0, "work").is_err());
    assert!(outside.join("work").join("keep").is_file());
}

fn split_reply(account: Option<&str>) -> serde_json::Value {
    let mut pane = serde_json::json!({"pane_id": "p7"});
    if let Some(account) = account {
        pane["account"] = account.into();
    }
    serde_json::json!({ "pane": pane })
}

#[test]
fn a_hub_that_dropped_the_account_is_reported_with_the_pane_it_created() {
    use crate::api::{Direction, Request};
    let split = |account: Option<&str>, no_account: bool| Request::PaneSplit {
        pane: Some(1),
        direction: Direction::Right,
        ratio: None,
        cwd: None,
        focus: false,
        command: None,
        profile: None,
        account: account.map(str::to_owned),
        no_account,
    };
    // An old hub's pane JSON has no `account` key at all.
    let error = verify_created(&split(Some("work"), false), &split_reply(None)).unwrap_err();
    assert_eq!(error.code, "account_unsupported");
    for needle in ["p7", "default login", "work", "pane close p7"] {
        assert!(
            error.message.contains(needle),
            "{needle}: {}",
            error.message
        );
    }
    verify_created(&split(Some("work"), false), &split_reply(Some("work"))).unwrap();
    assert!(verify_created(&split(Some("work"), false), &split_reply(Some("other"))).is_err());
    // Nothing was requested: inheritance and --no-account are not compared.
    verify_created(&split(None, false), &split_reply(None)).unwrap();
    verify_created(&split(None, true), &split_reply(None)).unwrap();
    // Tab and workspace replies carry the new pane inside the tab.
    let tab = |account: serde_json::Value| {
        serde_json::json!({"tab": {"active_pane": "p9", "panes": [
            {"pane_id": "p8", "account": "work"},
            {"pane_id": "p9", "account": account},
        ]}})
    };
    let create = Request::Workspace(crate::workspace::Request::TabCreate {
        workspace: None,
        name: None,
        cwd: None,
        env: BTreeMap::new(),
        command: None,
        profile: None,
        account: Some("work".into()),
        focus: false,
        current: None,
    });
    verify_created(&create, &tab("work".into())).unwrap();
    let error = verify_created(&create, &tab(serde_json::Value::Null)).unwrap_err();
    assert!(error.message.contains("p9"), "{}", error.message);
    let workspace = Request::Workspace(crate::workspace::Request::WorkspaceCreate {
        name: None,
        cwd: None,
        env: BTreeMap::new(),
        command: None,
        profile: None,
        account: Some("work".into()),
        focus: false,
    });
    let old = serde_json::json!({"workspace": {"tabs": [
        {"active_pane": "p3", "panes": [{"pane_id": "p3", "label": null}]}
    ]}});
    let error = verify_created(&workspace, &old).unwrap_err();
    assert!(error.message.contains("p3") && error.message.contains("default login"));
    assert!(verify_created(&workspace, &serde_json::json!({})).is_err());
    // Requests that create nothing are never checked.
    verify_created(&Request::AccountList, &serde_json::json!({})).unwrap();
}
