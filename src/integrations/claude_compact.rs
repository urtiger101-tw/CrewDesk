//! Per-process Claude status-line relay. No Claude settings files are written.
use crate::api::Request as ApiRequest;
use crate::claude_compact::Request;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PANE: &str = "CREWDESK_COMPACT_PANE";
const TOKEN: &str = "CREWDESK_COMPACT_TOKEN";
const HUD: &str = "CREWDESK_COMPACT_HUD";

#[cfg(windows)]
fn find_windows_bash(explicit: Option<PathBuf>, dirs: &[PathBuf], installs: &[PathBuf]) -> PathBuf {
    if let Some(path) = explicit
        && path.is_file()
        && path.file_name().is_some_and(|name| {
            matches!(
                name.to_string_lossy().to_ascii_lowercase().as_str(),
                "bash.exe" | "sh.exe" | "bash" | "sh"
            )
        })
    {
        return path;
    }
    for dir in dirs {
        if dir.join("git.exe").is_file() {
            for candidate in [dir.join("bash.exe"), dir.join("../bin/bash.exe")] {
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    for install in installs {
        let candidate = install.join("bin/bash.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

fn send(request: Request) -> crate::api::ApiResult {
    crate::client::request(ApiRequest::ClaudeCompact(request))
}

fn shell_path() -> PathBuf {
    #[cfg(windows)]
    {
        let dirs = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        let installs = [
            ("ProgramFiles", "Git"),
            ("ProgramFiles(x86)", "Git"),
            ("LOCALAPPDATA", "Programs/Git"),
        ]
        .iter()
        .filter_map(|(name, relative)| {
            std::env::var_os(name).map(|base| PathBuf::from(base).join(relative))
        })
        .collect::<Vec<_>>();
        find_windows_bash(
            std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from),
            &dirs,
            &installs,
        )
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/bin/sh")
    }
}

// PowerShell's encoded command has no shell metacharacters and works when Claude's
// outer shell is either Git Bash or PowerShell. PowerShell string literals escape '.
#[cfg(windows)]
fn hook_command(exe: &Path, verb: &str, bash: bool) -> Result<String> {
    let path = exe.to_str().context("hub executable path is not Unicode")?;
    let direct_path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let forward_path = direct_path.replace('\\', "/");
    let bytes = forward_path.as_bytes();
    if bash
        && bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1..3] == *b":/"
        && !forward_path
            .split('/')
            .any(|part| part == "." || part == ".." || part.ends_with('.'))
        && bytes[3..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
    {
        return Ok(format!("{forward_path} integration claude-compact {verb}"));
    }
    let path = path.replace('\'', "''");
    let script = format!("& '{path}' integration claude-compact {verb}");
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        encoded.push(char::from(alphabet[((n >> 18) & 63) as usize]));
        encoded.push(char::from(alphabet[((n >> 12) & 63) as usize]));
        encoded.push(if chunk.len() > 1 {
            char::from(alphabet[((n >> 6) & 63) as usize])
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            char::from(alphabet[(n & 63) as usize])
        } else {
            '='
        });
    }
    Ok(format!(
        "powershell.exe -NoProfile -NonInteractive -EncodedCommand {encoded}"
    ))
}

#[cfg(not(windows))]
fn hook_command(exe: &Path, verb: &str, _bash: bool) -> Result<String> {
    let path = exe.to_str().context("hub executable path is not Unicode")?;
    Ok(format!(
        "'{}' integration claude-compact {verb}",
        path.replace('\'', "'\\''")
    ))
}

fn read_status_line(paths: &[PathBuf]) -> Result<Value> {
    let mut status = None;
    for path in paths {
        let data = match std::fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        let settings: Value = serde_json::from_slice(&data)
            .with_context(|| format!("invalid Claude settings: {}", path.display()))?;
        if let Some(value) = settings.get("statusLine") {
            status = Some(value.clone());
        }
    }
    let value = status.unwrap_or_else(|| json!({"type":"command", "command":""}));
    if value.get("type").and_then(Value::as_str) != Some("command")
        || value.get("command").and_then(Value::as_str).is_none()
    {
        bail!("Claude statusLine is not a command; cannot preserve it");
    }
    Ok(value)
}

fn settings_paths() -> Result<Vec<PathBuf>> {
    let home = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|p| p.join(".claude")))
        .context("cannot locate Claude configuration directory")?;
    Ok(settings_paths_for(&home, &std::env::current_dir()?))
}

fn settings_paths_for(home: &Path, cwd: &Path) -> Vec<PathBuf> {
    let project = cwd.join(".claude");
    vec![
        home.join("settings.json"),
        project.join("settings.json"),
        project.join("settings.local.json"),
    ]
}

fn native_claude() -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let path = dir.join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("native {name} was not found on PATH; shell shims cannot identify the Claude process")
}

fn valid_session(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn sample(input: &[u8]) -> Option<(String, f64, u64)> {
    let value: Value = serde_json::from_slice(input).ok()?;
    let id = value.get("session_id")?.as_str()?.to_owned();
    let five = value.get("rate_limits")?.get("five_hour")?;
    let used = five.get("used_percentage")?.as_f64()?;
    let reset = five.get("resets_at")?.as_u64()?;
    if !valid_session(&id) || !(0.0..=100.0).contains(&used) {
        return None;
    }
    Some((id, used, reset))
}

fn validate_claude_args(args: &[String]) -> Result<()> {
    if args.iter().any(|a| {
        a == "--settings"
            || a.starts_with("--settings=")
            || a == "--setting-sources"
            || a.starts_with("--setting-sources=")
    }) {
        bail!("--settings and --setting-sources cannot be combined with claude-compact run");
    }
    if args
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-p" || a == "--print" || a.starts_with("--print="))
    {
        bail!("claude-compact run requires interactive Claude; -p and --print are not supported");
    }
    Ok(())
}

fn status_request(
    input: &[u8],
    pane: usize,
    token: String,
    observed_at_ms: u64,
) -> Option<Request> {
    if let Some((session_id, used_percentage, resets_at)) = sample(input) {
        Some(Request::Report {
            pane,
            token,
            session_id,
            used_percentage,
            resets_at,
            observed_at_ms,
        })
    } else {
        serde_json::from_slice::<Value>(input)
            .ok()
            .and_then(|value| {
                let session_id = value.get("session_id")?.as_str()?;
                valid_session(session_id).then(|| Request::Observe {
                    pane,
                    token,
                    session_id: session_id.to_owned(),
                    observed_at_ms,
                })
            })
    }
}

fn hook(verb: &str) -> Result<i32> {
    let observed_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or(0);
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    if verb == "_report" {
        let request: Request = serde_json::from_slice(&input)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match send(request.clone()) {
                Err(error) if error.code == "invalid_token" && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => break,
            }
        }
        return Ok(0);
    }
    let pane = std::env::var(PANE)?.parse::<usize>()?;
    let token = std::env::var(TOKEN)?;
    let report = if verb == "_status" {
        status_request(&input, pane, token, observed_at_ms)
    } else {
        serde_json::from_slice::<Value>(&input).ok().and_then(|v| {
            if v.get("hook_event_name")?.as_str()? != "PostCompact"
                || v.get("trigger")?.as_str()? != "manual"
            {
                return None;
            }
            let session_id = v.get("session_id")?.as_str()?;
            if !valid_session(session_id) {
                return None;
            }
            Some(Request::PostCompact {
                pane,
                token,
                session_id: session_id.to_owned(),
            })
        })
    };
    if let Some(request) = report
        && let Ok(exe) = std::env::current_exe()
        && let Ok(mut worker) = Command::new(exe)
            .args(["integration", "claude-compact", "_report"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        && let Some(mut stdin) = worker.stdin.take()
    {
        let _ = serde_json::to_writer(&mut stdin, &request);
    }
    if verb == "_status" {
        let hud = std::env::var(HUD).unwrap_or_default();
        if !hud.is_empty() {
            let shell = shell_path();
            let powershell = Path::new(&shell).file_name().is_some_and(|s| {
                s.to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with("powershell")
            });
            let mut child = Command::new(shell)
                .arg(if powershell { "-Command" } else { "-c" })
                .arg(hud)
                .stdin(Stdio::piped())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(&input);
            }
            let _ = child.wait();
        }
    }
    Ok(0)
}

pub(super) fn run(args: &[String], current: Option<usize>) -> Result<i32> {
    let (verb, rest) = args
        .split_first()
        .context("usage: claude-compact run [-- CLAUDE_ARGS...] | status [pN]")?;
    if verb == "_status" || verb == "_post" || verb == "_report" {
        return hook(verb).or(Ok(0));
    }
    if verb == "status" {
        let pane = match rest {
            [] => current,
            [p] => crate::api::parse_pane_id(p),
            _ => None,
        }
        .context("status requires a pane ID or CREWDESK_PANE_ID")?;
        return crate::client::api(ApiRequest::ClaudeCompact(Request::Status { pane }));
    }
    if verb != "run" {
        bail!("usage: claude-compact run [-- CLAUDE_ARGS...] | status [pN]");
    }
    if !cfg!(windows) {
        bail!("claude-compact run currently supports Windows only");
    }
    let pane = current.context("run must be started inside a CrewDesk pane")?;
    let claude_args = if rest.is_empty() {
        &[][..]
    } else {
        rest.strip_prefix(&["--".to_string()])
            .context("Claude arguments must follow --")?
    };
    validate_claude_args(claude_args)?;
    send(Request::Status { pane })
        .context("Claude compact is unavailable in this hub; update/restart the hub")?;
    let exe = std::env::current_exe()?;
    let mut status_line = read_status_line(&settings_paths()?)?;
    let hud = status_line["command"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let bash = !shell_path().file_name().is_some_and(|name| {
        name.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("powershell")
    });
    status_line["command"] = hook_command(&exe, "_status", bash)?.into();
    let mut post_hook = json!({"type":"command", "command":hook_command(&exe, "_post", bash)?});
    if bash {
        post_hook["shell"] = "bash".into();
    }
    let settings = json!({"statusLine": status_line, "hooks": {"PostCompact": [{"matcher":"manual", "hooks":[post_hook]}]}});
    let mut random = [0u8; 32];
    getrandom::fill(&mut random)
        .map_err(|_| anyhow::anyhow!("operating system randomness unavailable"))?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let mut child = Command::new(native_claude()?)
        .args(claude_args)
        .arg("--settings")
        .arg(settings.to_string())
        .env(PANE, pane.to_string())
        .env(TOKEN, &token)
        .env(HUD, hud)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .context("starting Claude")?;
    if let Err(error) = send(Request::Enable {
        pane,
        token: token.clone(),
        process_id: child.id(),
    }) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("enabling Claude compact");
    }
    let result = child.wait();
    let _ = send(Request::Disable { pane, token });
    Ok(result?.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_requires_five_hour_and_valid_values() {
        assert_eq!(sample(br#"{"session_id":"s","rate_limits":{"five_hour":{"used_percentage":95,"resets_at":123}}}"#), Some(("s".into(), 95.0, 123)));
        assert!(sample(br#"{"session_id":"s","rate_limits":{"seven_day":{"used_percentage":99,"resets_at":123}}}"#).is_none());
        assert!(sample(br#"{"session_id":"s","rate_limits":{"five_hour":{"used_percentage":101,"resets_at":123}}}"#).is_none());
        assert!(sample(b"not json").is_none());
    }

    #[test]
    fn status_line_uses_highest_precedence_without_losing_attributes() {
        let dir =
            std::env::temp_dir().join(format!("crewdesk-compact-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = [
            dir.join("user.json"),
            dir.join("project.json"),
            dir.join("local.json"),
        ];
        std::fs::write(
            &paths[0],
            r#"{"statusLine":{"type":"command","command":"user"}}"#,
        )
        .unwrap();
        std::fs::write(
            &paths[1],
            r#"{"statusLine":{"type":"command","command":"project"}}"#,
        )
        .unwrap();
        std::fs::write(
            &paths[2],
            r#"{"statusLine":{"type":"command","command":"local","padding":4}}"#,
        )
        .unwrap();
        let value = read_status_line(&paths).unwrap();
        assert_eq!(value["command"], "local");
        assert_eq!(value["padding"], 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn session_observation_handles_missing_quota() {
        assert_eq!(
            status_request(br#"{"session_id":"one"}"#, 4, "t".into(), 42),
            Some(Request::Observe {
                pane: 4,
                token: "t".into(),
                session_id: "one".into(),
                observed_at_ms: 42
            })
        );
        assert_eq!(
            status_request(
                br#"{"session_id":"two","rate_limits":{"seven_day":{"used_percentage":99}}}"#,
                4,
                "t".into(),
                42
            ),
            Some(Request::Observe {
                pane: 4,
                token: "t".into(),
                session_id: "two".into(),
                observed_at_ms: 42
            })
        );
        assert!(status_request(br#"{"session_id":""}"#, 4, "t".into(), 42).is_none());
        assert!(matches!(status_request(br#"{"session_id":"one","rate_limits":{"five_hour":{"used_percentage":95,"resets_at":123}}}"#, 4, "t".into(), 42), Some(Request::Report { observed_at_ms: 42, .. })));
    }

    #[test]
    fn interactive_args_reject_print_but_allow_normal_resume() {
        assert!(validate_claude_args(&["--resume".into(), "session".into()]).is_ok());
        assert!(validate_claude_args(&["-p".into(), "query".into()]).is_err());
        assert!(validate_claude_args(&["--print".into()]).is_err());
        assert!(validate_claude_args(&["--".into(), "-p".into()]).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn windows_subdirectory_uses_its_own_project_settings() {
        let root =
            std::env::temp_dir().join(format!("crewdesk-compact-root-{}", std::process::id()));
        let child = root.join("sub");
        let config = root.join("home");
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::create_dir_all(child.join(".claude")).unwrap();
        std::fs::write(
            root.join(".claude/settings.local.json"),
            r#"{"statusLine":{"type":"command","command":"root"}}"#,
        )
        .unwrap();
        std::fs::write(
            child.join(".claude/settings.local.json"),
            r#"{"statusLine":{"type":"command","command":"child"}}"#,
        )
        .unwrap();
        assert_eq!(
            read_status_line(&settings_paths_for(&config, &child)).unwrap()["command"],
            "child"
        );
        std::fs::create_dir_all(root.join(".git")).unwrap();
        assert_eq!(
            read_status_line(&settings_paths_for(&config, &child)).unwrap()["command"],
            "child"
        );
        assert_eq!(
            read_status_line(&settings_paths_for(&config, &root)).unwrap()["command"],
            "root"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_bash_found_off_path_and_explicit_override_wins() {
        let root =
            std::env::temp_dir().join(format!("crewdesk-compact-git-{}", std::process::id()));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin/bash.exe"), b"").unwrap();
        std::fs::create_dir_all(root.join("custom")).unwrap();
        std::fs::write(root.join("custom/sh.exe"), b"").unwrap();
        assert_eq!(
            find_windows_bash(None, &[], std::slice::from_ref(&root)),
            root.join("bin/bash.exe")
        );
        assert_eq!(
            find_windows_bash(
                Some(root.join("custom/sh.exe")),
                &[],
                std::slice::from_ref(&root)
            ),
            root.join("custom/sh.exe")
        );
        assert_eq!(
            find_windows_bash(
                Some(root.join("missing.exe")),
                &[],
                std::slice::from_ref(&root)
            ),
            root.join("bin/bash.exe")
        );
        assert_eq!(
            find_windows_bash(None, &[], &[]),
            PathBuf::from("powershell.exe")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    proptest::proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// The Git Bash hook uses direct argv for ordinary paths, while names
        /// that need shell quoting still use the encoded invocation (9c58d9a).
        #[test]
        fn prop_hooks_safe_windows_paths_use_direct_invocation(
            drive in "[a-zA-Z]",
            parts in proptest::collection::vec("[a-z0-9_-]{1,8}", 1..5),
            verb in proptest::sample::select(vec!["_status", "_post_compact"]),
        ) {
            let path = format!(r"{drive}:\{}\hub.exe", parts.join("\\"));
            let ordinary = format!("{drive}:/{}/hub.exe integration claude-compact {verb}", parts.join("/"));
            proptest::prop_assert_eq!(hook_command(Path::new(&path), verb, true).unwrap(), ordinary);
            let complex = format!(r"{drive}:\qa space\{}\hub.exe", parts.join("\\"));
            let fallback = hook_command(Path::new(&complex), verb, true).unwrap();
            proptest::prop_assert!(fallback.starts_with("powershell.exe -NoProfile -NonInteractive -EncodedCommand "));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_safe_hook_path_uses_fast_direct_command() {
        assert_eq!(
            hook_command(
                Path::new(r"C:\Users\eda\AppData\Local\Programs\CrewDesk\crewdesk-hub.exe"),
                "_status",
                true
            )
            .unwrap(),
            "C:/Users/eda/AppData/Local/Programs/CrewDesk/crewdesk-hub.exe integration claude-compact _status"
        );
        assert_eq!(
            hook_command(
                Path::new(r"\\?\D:\CrewDesk\target\debug\crewdesk-hub.exe"),
                "_status",
                true
            )
            .unwrap(),
            "D:/CrewDesk/target/debug/crewdesk-hub.exe integration claude-compact _status"
        );
        assert!(
            hook_command(
                Path::new(r"\\?\UNC\server\share\crewdesk.exe"),
                "_status",
                true
            )
            .unwrap()
            .starts_with("powershell.exe ")
        );
        assert!(
            hook_command(
                Path::new(r"\\?\D:\CrewDesk\..\crewdesk.exe"),
                "_status",
                true
            )
            .unwrap()
            .starts_with("powershell.exe ")
        );
        assert!(
            hook_command(Path::new(r"C:\safe\crewdesk.exe"), "_status", false)
                .unwrap()
                .starts_with("powershell.exe ")
        );
        assert!(
            hook_command(
                Path::new(r"C:\Program Files\CrewDesk\crewdesk-hub.exe"),
                "_status",
                true
            )
            .unwrap()
            .starts_with("powershell.exe ")
        );
        assert!(
            hook_command(Path::new(r"C:\safe\unsafe&name.exe"), "_status", true)
                .unwrap()
                .starts_with("powershell.exe ")
        );
        let dir =
            std::env::temp_dir().join(format!("crewdesk_compact_fast_{}", std::process::id()));
        let exe = dir.join("fake.exe");
        let command = hook_command(&exe, "_status", true).unwrap();
        if command.starts_with("powershell.exe ") {
            eprintln!(
                "fast-shell execution NOT_RUN: temporary path contains shell-unsafe characters"
            );
            return;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("fake.rs");
        std::fs::write(&source, r#"use std::io::{Read,Write}; fn main(){let mut b=Vec::new();std::io::stdin().read_to_end(&mut b).unwrap();std::io::stdout().write_all(&b).unwrap();}"#).unwrap();
        assert!(
            Command::new("rustc")
                .arg(&source)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        let bytes = b"JSON\r\n\x1b[31mtest\xff\n";
        let shell = shell_path();
        if shell
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("powershell")
        {
            eprintln!("fast-shell execution NOT_RUN: Git Bash is unavailable");
            std::fs::remove_dir_all(dir).unwrap();
            return;
        }
        {
            let mut child = Command::new(shell)
                .arg("-c")
                .arg(&command)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(bytes).unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, bytes);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_hook_command_round_trips_bytes_through_both_shells() {
        let dir = std::env::temp_dir().join(format!("crewdesk compact ' {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("fake.rs");
        let exe = dir.join("fake hud.exe");
        std::fs::write(&source, r#"use std::io::{Read,Write}; fn main(){let mut b=Vec::new();std::io::stdin().read_to_end(&mut b).unwrap();std::io::stdout().write_all(&b).unwrap();}"#).unwrap();
        assert!(
            Command::new("rustc")
                .arg(&source)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        let command = hook_command(&exe, "_status", false).unwrap();
        let bytes = b"JSON\r\n\x1b[31mtest\xff\n";
        for shell in [PathBuf::from("powershell.exe"), shell_path()] {
            let powershell = shell
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("powershell");
            let mut child = Command::new(shell)
                .arg(if powershell { "-Command" } else { "-c" })
                .arg(&command)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(bytes).unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, bytes);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
