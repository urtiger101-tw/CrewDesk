use super::*;
use std::fs;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "crewdesk-profiles-{}",
            crate::net::devices::random_hex::<16>().unwrap()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
    fn managed(&self) -> PathBuf {
        self.0.join("profiles.toml")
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
                .starts_with("crewdesk-profiles-")
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn profile() -> AgentProfile {
    AgentProfile {
        name: "codex-work".into(),
        command: "codex".into(),
        args: Vec::new(),
        env: BTreeMap::from([("CODEX_HOME".into(), "PROFILE_SENTINEL_secret".into())]),
        cwd: None,
        description: "work".into(),
    }
}

#[test]
fn profile_schema_checks_names_env_args_and_absolute_cwd() {
    let valid = profile();
    valid.validate().unwrap();
    for name in ["", "Upper", "-bad", "../bad", "bad name", "bad\n"] {
        let mut p = valid.clone();
        p.name = name.into();
        assert!(p.validate().is_err());
    }
    for key in [
        "CREWDESK_SECRET",
        "CREW_PRIVATE",
        "CREWXYZ",
        "TMUXLIKE_X",
        "1BAD",
        "A-B",
    ] {
        let mut p = valid.clone();
        p.env = BTreeMap::from([(key.into(), "value".into())]);
        assert!(p.validate().is_err());
    }
    if cfg!(windows) {
        let mut p = valid.clone();
        p.env.insert("userprofile".into(), "value".into());
        assert!(p.validate().is_err());
    }
    let mut p = valid.clone();
    p.cwd = Some("relative".into());
    assert!(p.validate().is_err());
    let mut p = valid.clone();
    p.command = "echo\nsecond".into();
    assert!(p.validate().is_err());
    let mut p = valid.clone();
    p.args = vec!["x".into(); 65];
    assert!(p.validate().is_err());
    let mut p = valid.clone();
    p.args = vec!["x".repeat(1025)];
    assert!(p.validate().is_err());
    let mut p = valid.clone();
    p.env = (0..33).map(|n| (format!("KEY_{n}"), "v".into())).collect();
    assert!(p.validate().is_err());
    let mut p = valid.clone();
    p.env.insert("KEY".into(), "a\0b".into());
    assert!(p.validate().is_err());
    let mut p = valid;
    p.description = "x".repeat(161);
    assert!(p.validate().is_err());
}

#[test]
fn profile_command_line_quotes_whitespace_apostrophe_and_shell_syntax() {
    let mut p = profile();
    p.command = "tool path".into();
    p.args = vec![
        "a b".into(),
        "it's".into(),
        "$(echo BAD);&".into(),
        "".into(),
    ];
    assert_eq!(
        p.command_line(ShellKind::PowerShell),
        "& 'tool path' 'a b' 'it''s' '$(echo BAD);&' ''"
    );
    assert_eq!(
        p.command_line(ShellKind::Posix),
        "'tool path' 'a b' 'it'\\''s' '$(echo BAD);&' ''"
    );
}

#[test]
fn profile_rejects_smart_quotes_in_command() {
    for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let mut p = profile();
        p.command = format!("tool{quote}executable");
        assert!(
            p.validate().is_err(),
            "accepted U+{:04X} in command",
            quote as u32
        );
    }
}

#[test]
fn profile_rejects_smart_quotes_in_args() {
    for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let mut p = profile();
        p.args = vec![format!("literal{quote}$(echo untrusted)")];
        assert!(
            p.validate().is_err(),
            "accepted U+{:04X} in args",
            quote as u32
        );
    }
}

#[test]
fn profile_rejects_control_characters_in_command() {
    for control in ['\0', '\n', '\r', '\t', '\u{001b}', '\u{007f}', '\u{0085}'] {
        let mut p = profile();
        p.command = format!("tool{control}executable");
        assert!(
            p.validate().is_err(),
            "accepted U+{:04X} in command",
            control as u32
        );
    }
}

#[test]
fn profile_rejects_control_characters_in_args() {
    for control in ['\0', '\n', '\r', '\t', '\u{001b}', '\u{007f}', '\u{0085}'] {
        let mut p = profile();
        p.args = vec![format!("literal{control}argument")];
        assert!(
            p.validate().is_err(),
            "accepted U+{:04X} in args",
            control as u32
        );
    }
}

#[test]
fn profile_accepts_literal_ascii_apostrophes() {
    let mut p = profile();
    p.command = "tool's executable".into();
    p.args = vec!["it's literal".into()];
    p.validate().unwrap();
    assert_eq!(
        p.command_line(ShellKind::PowerShell),
        "& 'tool''s executable' 'it''s literal'"
    );
    assert_eq!(
        p.command_line(ShellKind::Posix),
        "'tool'\\''s executable' 'it'\\''s literal'"
    );
}

#[test]
fn profile_resolve_explicit_env_and_cwd_win_and_command_conflicts() {
    let mut p = profile();
    p.cwd = Some(
        std::env::temp_dir()
            .join("profile-default-cwd")
            .to_string_lossy()
            .into(),
    );
    let loaded = || {
        vec![Loaded {
            profile: p.clone(),
            source: Source::Config,
        }]
    };
    let result = resolve_loaded(
        loaded(),
        "codex-work",
        BTreeMap::from([("CODEX_HOME".into(), "explicit".into())]),
        None,
        Some(std::env::temp_dir().to_string_lossy().into()),
    )
    .unwrap();
    assert_eq!(result.env["CODEX_HOME"], "explicit");
    assert!(result.cwd.is_some());
    assert_eq!(
        resolve_loaded(loaded(), "codex-work", BTreeMap::new(), None, None)
            .unwrap()
            .cwd,
        p.cwd
    );
    assert!(
        resolve_loaded(
            loaded(),
            "codex-work",
            BTreeMap::new(),
            Some("echo x"),
            None
        )
        .is_err()
    );
    assert_eq!(
        resolve_loaded(loaded(), "missing", BTreeMap::new(), None, None)
            .err()
            .unwrap()
            .code,
        "profile_not_found"
    );
}

#[test]
fn profile_managed_updates_reload_and_reject_cross_source_duplicate() {
    let fixture = Fixture::new();
    let path = fixture.managed();
    let mut cfg = Config::default();
    edit_managed_at(&cfg, &path, |profiles| {
        profiles.push(profile());
        Ok(())
    })
    .unwrap();
    let loaded = load_all_at(&cfg, &path).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].source, Source::Managed);
    cfg.profiles.push(profile());
    let error = load_all_at(&cfg, &path).unwrap_err();
    assert!(error.message.contains("config.toml"));
    assert!(error.message.contains("profiles.toml"));
    cfg.profiles.clear();
    edit_managed_at(&cfg, &path, |profiles| {
        profiles[0].description = "changed".into();
        Ok(())
    })
    .unwrap();
    assert_eq!(
        load_all_at(&cfg, &path).unwrap()[0].profile.description,
        "changed"
    );
    edit_managed_at(&cfg, &path, |profiles| {
        profiles.clear();
        Ok(())
    })
    .unwrap();
    assert!(load_all_at(&cfg, &path).unwrap().is_empty());
}

#[test]
fn profile_summaries_debug_and_parse_errors_do_not_disclose_env_values() {
    let fixture = Fixture::new();
    let path = fixture.managed();
    let mut cfg = Config::default();
    cfg.profiles.push(profile());
    assert!(!format!("{cfg:?}").contains("PROFILE_SENTINEL_secret"));
    let summary = summaries_at(&cfg, &path).unwrap();
    let encoded = summary.to_string();
    assert!(!encoded.contains("PROFILE_SENTINEL_secret"));
    assert_eq!(summary["profiles"][0].as_object().unwrap().len(), 3);
    fs::write(
        &path,
        "[[profiles]]\nenv = { KEY = 'PROFILE_SENTINEL_secret' }\nname = [\n",
    )
    .unwrap();
    let error = load_all_at(&Config::default(), &path).unwrap_err();
    assert!(!error.message.contains("PROFILE_SENTINEL_secret"));
    let config = fixture.0.join("config.toml");
    fs::copy(&path, &config).unwrap();
    assert!(
        !Config::load_from(&config)
            .unwrap_err()
            .contains("PROFILE_SENTINEL_secret")
    );
}

#[cfg(unix)]
#[test]
fn profile_managed_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let path = fixture.managed();
    edit_managed_at(&Config::default(), &path, |profiles| {
        profiles.push(profile());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[cfg(windows)]
#[test]
fn profile_managed_windows_acl_is_private_and_parent_acl_is_unchanged() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    struct AclFacts {
        sddl: String,
        protected: bool,
        only_user_system: bool,
        has_user: bool,
        has_system: bool,
        owned_by_user: bool,
    }

    let fixture = Fixture::new();
    let path = fixture.managed();
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let inspect_acl = |path: &Path, is_dir: bool| {
        let path = path.to_string_lossy();
        let path = path
            .strip_prefix(r"\\?\")
            .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(&path);
        let script = r#"
$ErrorActionPreference = 'Stop'
$path = $env:CREWDESK_PROFILE_ACL_PATH
if ($env:CREWDESK_PROFILE_ACL_DIRECTORY -eq '1') {
    $acl = [System.IO.Directory]::GetAccessControl($path)
} else {
    $acl = [System.IO.File]::GetAccessControl($path)
}
$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$rules = $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])
$only = $true
$hasUser = $false
$hasSystem = $false
foreach ($rule in $rules) {
    $sid = $rule.IdentityReference.Value
    if ($sid -ne $user -and $sid -ne 'S-1-5-18') { $only = $false }
    if ($rule.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow) {
        if ($sid -eq $user) { $hasUser = $true }
        if ($sid -eq 'S-1-5-18') { $hasSystem = $true }
    }
}
[Console]::WriteLine($acl.GetSecurityDescriptorSddlForm([System.Security.AccessControl.AccessControlSections]::All))
[Console]::WriteLine($acl.AreAccessRulesProtected)
[Console]::WriteLine($only)
[Console]::WriteLine($hasUser)
[Console]::WriteLine($hasSystem)
[Console]::WriteLine(($acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value -eq $user))
"#;
        let output = Command::new(&powershell)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ])
            .env("CREWDESK_PROFILE_ACL_PATH", path)
            .env(
                "CREWDESK_PROFILE_ACL_DIRECTORY",
                if is_dir { "1" } else { "0" },
            )
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "ACL read failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        let mut lines = text.lines();
        let sddl = lines.next().unwrap().to_owned();
        let mut boolean = || match lines.next().unwrap() {
            "True" => true,
            "False" => false,
            _ => panic!("ACL probe returned an invalid boolean"),
        };
        let facts = AclFacts {
            sddl,
            protected: boolean(),
            only_user_system: boolean(),
            has_user: boolean(),
            has_system: boolean(),
            owned_by_user: boolean(),
        };
        assert!(lines.next().is_none(), "ACL probe returned unexpected data");
        facts
    };
    let parent_before = inspect_acl(&fixture.0, true).sddl;
    for description in ["created", "replaced"] {
        edit_managed_at(&Config::default(), &path, |profiles| {
            if profiles.is_empty() {
                profiles.push(profile());
            }
            profiles[0].description = description.into();
            Ok(())
        })
        .unwrap();
        assert!(
            inspect_acl(&fixture.0, true).sddl == parent_before,
            "profile write changed parent ACL"
        );
        let file = inspect_acl(&path, false);
        assert!(file.protected, "profile file still inherits parent ACL");
        assert!(
            file.only_user_system && file.has_user && file.has_system && file.owned_by_user,
            "profile file ACL must grant access only to its owner and SYSTEM"
        );
        crate::net::permissions::verify_private(&path, false).unwrap();
    }
}
