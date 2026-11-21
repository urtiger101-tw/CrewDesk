use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

// https://github.com/stevenke1981/linux-bash-command/blob/
// 617a90c73554ccb5a6c6eebc631e26c78948927a/src/registry.rs
// The upstream MIT license is in tests/fixtures/agentcmd-LICENSE.txt.
const UPSTREAM: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/agentcmd_registry_617a90c.rs"
));
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "crew-agentcmd-installer-{}-{}-{}",
            std::process::id(),
            store::stamp(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn stage(&self) -> (InstallStage, PathBuf) {
        let stage = InstallStage::new(&self.0).unwrap();
        let binary = stage.root.join("fixture-agentcmd");
        fs::write(&binary, b"agentcmd binary").unwrap();
        (stage, binary)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pinned_registry_covers_names_conflicts_and_bracket() {
    let utilities = parse_registry(UPSTREAM).unwrap();
    assert_eq!(utilities.len(), 46);
    assert_eq!(
        utilities.iter().filter(|u| u.conflict.is_some()).count(),
        13
    );
    let bracket = utilities.iter().find(|u| u.name == "[").unwrap();
    assert_eq!(bracket.id, "agentcmd.bracket");
    assert_eq!(
        utilities
            .iter()
            .find(|u| u.name == "sort")
            .unwrap()
            .conflict
            .as_deref(),
        Some("PowerShell, Windows System32")
    );
    let listed = utilities
        .iter()
        .map(|u| u.name.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    validate_list(&utilities, &listed).unwrap();
    assert!(validate_list(&utilities, "wc\n").is_err());
    assert!(validate_list(&utilities, &format!("{listed}\nwc\n")).is_err());
    assert!(validate_list(&utilities, &format!("{listed}\nunregistered\n")).is_err());
}

#[test]
fn registry_rejects_unsafe_paths_duplicates_and_unparsed_entries() {
    for source in [
        UPSTREAM.replace("name: \"wc\"", "name: \"../wc\""),
        UPSTREAM.replace("name: \"wc\"", "name: \"cat\""),
        UPSTREAM.replace("name: \"wc\"", "name: \"bracket\""),
        UPSTREAM.replace(
            "summary: \"Count input lines, words and bytes\"",
            "summary: missing",
        ),
    ] {
        assert!(parse_registry(&source).is_err());
    }
}

#[cfg(windows)]
#[test]
fn child_process_paths_strip_windows_verbatim_prefix() {
    let path = Path::new(r"\\?\D:\agentcmd test\gitconfig");
    assert_eq!(
        child_path(path).unwrap(),
        Path::new(r"D:\agentcmd test\gitconfig")
    );
}

#[test]
fn registers_isolated_disabled_modules_and_preserves_managed_state() {
    let fixture = Fixture::new();
    let utilities = parse_registry(UPSTREAM).unwrap();
    let (mut stage, binary) = fixture.stage();
    let mut registry = store::Registry::default();
    register_modules(
        &fixture.0,
        &mut stage,
        &binary,
        "0.1.0",
        &utilities,
        &mut registry,
    )
    .unwrap();
    assert_eq!(registry.plugins.len(), 46);
    for utility in &utilities {
        let entry = &registry.plugins[&utility.id];
        assert!(!entry.enabled);
        let parsed = store::loaded(entry).unwrap();
        assert_eq!(parsed.path_dirs[0].path, "bin");
        assert_eq!(fs::read_dir(entry.root.join("bin")).unwrap().count(), 1);
        assert_eq!(
            fs::read(entry.root.join("bin").join(executable_name(&utility.name))).unwrap(),
            b"agentcmd binary"
        );
        assert!(!entry.root.starts_with(stage.root.join("shared")));
        if let Some(conflict) = &utility.conflict {
            assert!(parsed.description.contains(conflict));
        }
    }
    registry.plugins.get_mut("agentcmd.wc").unwrap().enabled = true;
    store::write(&fixture.0, &registry).unwrap();
    registry = store::read(&fixture.0).unwrap();
    fs::create_dir_all(stage.root.join("source")).unwrap();
    fs::create_dir_all(stage.root.join("target")).unwrap();
    let old_root = stage.root.clone();
    let (mut next_stage, next_binary) = fixture.stage();
    register_modules(
        &fixture.0,
        &mut next_stage,
        &next_binary,
        "0.1.0",
        &utilities,
        &mut registry,
    )
    .unwrap();
    assert!(registry.plugins["agentcmd.wc"].enabled);
    assert!(!registry.plugins["agentcmd.sort"].enabled);
    assert!(clean_old_build_artifacts(&fixture.0, &next_stage.root).is_empty());
    assert!(!old_root.join("source").exists());
    assert!(!old_root.join("target").exists());
    assert!(old_root.join("shared").is_dir());
    assert!(old_root.join("modules/agentcmd.wc/bin").is_dir());
}

#[test]
fn build_artifact_cleanup_failure_does_not_abort_registration() {
    let fixture = Fixture::new();
    let utilities = parse_registry(UPSTREAM).unwrap();
    let (mut stage, binary) = fixture.stage();
    let blocked = stage.root.join("source.tar");
    let blocked_config = stage.root.join("gitconfig");
    fs::create_dir_all(stage.root.join("target")).unwrap();
    fs::write(stage.root.join("target/temporary"), b"build cache").unwrap();
    fs::create_dir(stage.root.join("empty-template")).unwrap();
    #[cfg(windows)]
    let locked = [blocked.as_path(), blocked_config.as_path()].map(|path| {
        use std::os::windows::fs::OpenOptionsExt;
        fs::write(path, b"temporary artifact").unwrap();
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap()
    });
    #[cfg(unix)]
    for path in [&blocked, &blocked_config] {
        std::os::unix::fs::symlink("unrelated", path).unwrap();
    }
    let mut registry = store::Registry::default();
    let result = register_modules(
        &fixture.0,
        &mut stage,
        &binary,
        "0.1.0",
        &utilities,
        &mut registry,
    );
    let (modules, warnings) = result.expect("cleanup failure must not abort registration");
    assert_eq!(modules.len(), 46);
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("cannot clean new stage"));
    assert!(warnings[0].contains("source.tar"));
    assert!(warnings[1].contains("gitconfig"));
    assert!(!stage.root.join("target").exists());
    assert!(!stage.root.join("empty-template").exists());
    assert_eq!(registry.plugins.len(), 46);
    assert_eq!(store::read(&fixture.0).unwrap().plugins.len(), 46);
    assert!(stage.registered);
    assert!(stage.root.join("modules/agentcmd.wc/bin").is_dir());
    let root = stage.root.clone();
    drop(stage);
    assert!(root.join("modules/agentcmd.wc/bin").is_dir());
    #[cfg(windows)]
    drop(locked);
}

#[test]
fn failed_stage_cleans_new_directories_but_preserves_existing_user_data() {
    let fixture = Fixture::new();
    let existing = fixture.0.join("config/p-agentcmd.wc");
    fs::create_dir_all(&existing).unwrap();
    fs::write(existing.join("keep"), "user data").unwrap();
    let stage_path;
    {
        let (mut stage, _) = fixture.stage();
        stage_path = stage.root.clone();
        stage.user_dirs(&fixture.0, "agentcmd.wc").unwrap();
        stage.user_dirs(&fixture.0, "agentcmd.grep").unwrap();
        assert!(fixture.0.join("state/p-agentcmd.wc").is_dir());
    }
    assert!(!stage_path.exists());
    assert_eq!(
        fs::read_to_string(existing.join("keep")).unwrap(),
        "user data"
    );
    assert!(!fixture.0.join("state/p-agentcmd.wc").exists());
    assert!(!fixture.0.join("config/p-agentcmd.grep").exists());
    assert!(!fixture.0.join("state/p-agentcmd.grep").exists());
}

#[test]
fn registration_failure_removes_partial_stage_and_new_user_dirs() {
    let fixture = Fixture::new();
    let blocked = fixture.0.join("state/p-agentcmd.basename");
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    fs::write(&blocked, "existing file").unwrap();
    let utilities = parse_registry(UPSTREAM).unwrap();
    let (mut stage, binary) = fixture.stage();
    let stage_path = stage.root.clone();
    let mut registry = store::Registry::default();
    assert!(
        register_modules(
            &fixture.0,
            &mut stage,
            &binary,
            "0.1.0",
            &utilities,
            &mut registry,
        )
        .is_err()
    );
    drop(stage);
    assert!(!stage_path.exists());
    assert!(!fixture.0.join("config/p-agentcmd.bracket").exists());
    assert!(!fixture.0.join("state/p-agentcmd.bracket").exists());
    assert!(!fixture.0.join("config/p-agentcmd.basename").exists());
    assert_eq!(fs::read_to_string(blocked).unwrap(), "existing file");
    assert!(registry.plugins.is_empty());
    assert!(!fixture.0.join("registry.json").exists());
}

#[test]
fn older_managed_revision_preserves_enabled_state() {
    let fixture = Fixture::new();
    let utilities = parse_registry(UPSTREAM).unwrap();
    let (mut stage, binary) = fixture.stage();
    let mut registry = store::Registry::default();
    register_modules(
        &fixture.0,
        &mut stage,
        &binary,
        "0.1.0",
        &utilities,
        &mut registry,
    )
    .unwrap();
    let marker = stage.root.join(MARKER);
    let mut value: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    value["revision"] = json!("an-older-revision");
    store::atomic_json(&marker, &value).unwrap();
    registry.plugins.get_mut("agentcmd.wc").unwrap().enabled = true;
    let enabled = preflight(&fixture.0, &registry, &utilities).unwrap();
    assert_eq!(enabled.get("agentcmd.wc"), Some(&true));
}

#[test]
fn unrelated_id_collision_does_not_overwrite_or_register_anything() {
    let fixture = Fixture::new();
    let utilities = parse_registry(UPSTREAM).unwrap();
    let (mut stage, binary) = fixture.stage();
    let root = fixture.0.join("unrelated");
    fs::create_dir_all(root.join("bin")).unwrap();
    let raw = format!(
        "id = 'agentcmd.wc'\nname = 'Unrelated'\nversion = '1.0.0'\nmin_crew_version = '{}'\nplatforms = ['windows','linux','macos']\n[[path_dirs]]\npath = 'bin'\n",
        env!("CARGO_PKG_VERSION")
    );
    fs::write(root.join("crew-plugin.toml"), &raw).unwrap();
    let mut registry = store::Registry::default();
    registry.plugins.insert(
        "agentcmd.wc".into(),
        store::Entry {
            root: root.clone(),
            source: store::Source::Local { path: root.clone() },
            enabled: true,
            manifest_toml: raw,
            installed_at: 0,
        },
    );
    store::write(&fixture.0, &registry).unwrap();
    let before = fs::read(fixture.0.join("registry.json")).unwrap();
    registry = store::read(&fixture.0).unwrap();
    let error = register_modules(
        &fixture.0,
        &mut stage,
        &binary,
        "0.1.0",
        &utilities,
        &mut registry,
    )
    .unwrap_err();
    assert!(error.to_string().contains("unrelated"), "{error:#}");
    assert_eq!(registry.plugins.len(), 1);
    assert_eq!(registry.plugins["agentcmd.wc"].root, root);
    assert_eq!(fs::read(fixture.0.join("registry.json")).unwrap(), before);
}
