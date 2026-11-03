mod common;

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        if let (Ok(path), Ok(temp)) = (self.0.canonicalize(), std::env::temp_dir().canonicalize())
            && path.parent() == Some(temp.as_path())
        {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

#[test]
fn agentcmd_cli_reports_missing_cargo_and_rejects_offline_without_source() {
    let path = std::env::temp_dir().join(format!(
        "crew-agentcmd-cli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let root = TempDir(path);
    let run = |args: &[&str]| {
        common::command(&root.0)
            .args(args)
            .env("PATH", "")
            .env("CREWDESK_HOME", &root.0)
            .env("CREWDESK_PLUGIN_HOME", root.0.join("plugins"))
            .env("CREWDESK_STATE", root.0.join("state"))
            .env(
                "CREWDESK_SOCKET",
                format!("crewdesk-agentcmd-{}.sock", std::process::id()),
            )
            .output()
            .unwrap()
    };
    let offline = run(&["plugin", "agentcmd", "install", "--offline", "--yes"]);
    assert!(!offline.status.success());
    assert!(String::from_utf8_lossy(&offline.stderr).contains("--source"));
    let missing = run(&[
        "plugin",
        "agentcmd",
        "install",
        "--source",
        root.0.to_str().unwrap(),
        "--yes",
    ]);
    assert!(!missing.status.success());
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.to_ascii_lowercase().contains("cargo"), "{stderr}");
}
