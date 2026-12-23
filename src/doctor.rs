//! Offline-capable health checks for `crewdesk-hub doctor`.
//!
//! Every check yields `{id, status, summary, hint?, details}` where status is `pass`, `warn` or
//! `fail`. Nothing here needs a running daemon: an unreachable daemon is itself a failed check
//! with a hint, and the remaining checks still run. The command exits 0 unless a check failed.
use crate::api::{Reply, Request};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const HELP: &str = "crewdesk-hub doctor [--json] [--verbose]  Run health checks (works without a daemon); exit 1 if any check fails";

const DETAIL_HELP: &str = "\
Checks: daemon, version, paths, config, shim, shim_dir, injection_bundle,
        agent.claude, agent.codex, agent.agy, mcp, mcp_registered, environment, crashes.
crashes warns about panics recorded in the last 7 days; records never leave this machine.
mcp_registered only reads ~/.claude.json and ~/.codex/config.toml; it never writes them.
Colors and glyphs are off when stdout is not a terminal or NO_COLOR is set.
Status: pass (ok), warn (works, but worth a look), fail (needs fixing), skip (not applicable).
Options:
  --json         print {\"result\":{\"ok\":bool,\"checks\":[...],...}} on stdout
  --verbose, -v  show per-check details in the text output
Alias: crewdesk-hub --doctor
Exit: 0 when no check failed, 1 when any failed, 2 for a usage error.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warn,
    Fail,
    /// Not applicable here (for example, no agent configuration exists to inspect).
    Skip,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Warn => "warn",
            Status::Fail => "fail",
            Status::Skip => "skip",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub id: String,
    pub status: Status,
    pub summary: String,
    pub hint: Option<String>,
    pub details: Vec<String>,
    /// Print the details without `--verbose`.
    pub pinned: bool,
    /// Structured form of the details: `records` in JSON.
    pub records: Option<Value>,
}

impl Check {
    fn new(id: &str, status: Status, summary: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status,
            summary: summary.into(),
            hint: None,
            details: Vec::new(),
            pinned: false,
            records: None,
        }
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }

    pub fn to_json(&self) -> Value {
        let mut value = json!({
            "id": self.id,
            "status": self.status.as_str(),
            "summary": self.summary,
            "details": self.details,
        });
        if let Some(hint) = &self.hint {
            value["hint"] = hint.clone().into();
            value["fix"] = hint.clone().into();
        }
        if let Some(records) = &self.records {
            value["records"] = records.clone();
        }
        value
    }
}

pub fn ok(checks: &[Check]) -> bool {
    checks.iter().all(|check| check.status != Status::Fail)
}

pub fn snapshot() -> Value {
    let hazards: Vec<_> = ["NO_COLOR", "TERM", "CLICOLOR", "FORCE_COLOR"]
        .into_iter()
        .filter_map(|name| {
            let value = std::env::var(name).ok()?;
            let hazardous = match name {
                "NO_COLOR" => !value.is_empty(),
                "TERM" => value == "dumb",
                _ => value == "0",
            };
            hazardous.then(
                || json!({"name": name, "value": if name == "NO_COLOR" { "set" } else { &value }}),
            )
        })
        .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "executable": std::env::current_exe().ok(),
        "socket": crate::ipc::base_name(),
        "started_at_unix_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(),
        "environment_hazards": hazards,
        "pane_color_policy": "inherited NO_COLOR removed; TERM=xterm-256color; COLORTERM=truecolor; explicit pane overrides win",
        "chrome_color_policy": "resolved from each attaching client's environment and configured theme"
    })
}

// ------------------------------------------------------------------ individual checks

/// How long doctor waits for the daemon's own diagnostics: a wedged hub must not hang it.
pub const DAEMON_TIMEOUT: Duration = Duration::from_secs(5);
/// The error `query_daemon` reports when the daemon accepted no answer in time.
pub const DAEMON_TIMEOUT_ERROR: &str = "daemon did not answer within 5 s";

/// Run `query` on a worker thread and give up after `timeout`. A worker stuck on a wedged
/// pipe is abandoned; doctor is a short-lived process.
pub fn with_timeout<T: Send + 'static>(
    timeout: Duration,
    query: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(query());
    });
    rx.recv_timeout(timeout)
        .unwrap_or_else(|_| Err(DAEMON_TIMEOUT_ERROR.to_string()))
}

/// Ask the daemon for its diagnostics, bounded by `DAEMON_TIMEOUT`.
pub fn query_daemon() -> Result<Value, String> {
    with_timeout(DAEMON_TIMEOUT, || {
        match crate::client::request(Request::ServerDoctor) {
            Ok(Reply::Json(value)) => Ok(value),
            Ok(_) => Err("unexpected doctor response; update the daemon".to_string()),
            Err(error) => Err(error.to_string()),
        }
    })
}

pub fn check_daemon(daemon: &Result<Value, String>, socket: &str) -> Check {
    match daemon {
        Err(error) if error == DAEMON_TIMEOUT_ERROR => Check::new(
            "daemon",
            Status::Fail,
            format!("{DAEMON_TIMEOUT_ERROR} on {socket}"),
        )
        .hint(
            "the hub accepted the connection but is not responding; check the hub log, then \
             restart it (`crewdesk-hub kill-server` closes panes; save work first)",
        ),
        Ok(value) => Check::new(
            "daemon",
            Status::Pass,
            format!(
                "reachable on {socket} (pid {}, version {})",
                value["pid"],
                value["version"].as_str().unwrap_or("unknown")
            ),
        ),
        Err(error) => Check::new(
            "daemon",
            Status::Fail,
            format!("not reachable on {socket}: {error}"),
        )
        .hint(
            "start one with `crewdesk-hub new -d -s main` or open the CrewDesk desktop app; \
             if one should be running, check CREWDESK_SOCKET matches it",
        ),
    }
}

pub fn check_version(daemon: &Result<Value, String>, client: &str) -> Check {
    match daemon {
        Err(_) => Check::new(
            "version",
            Status::Warn,
            format!("client {client}; daemon version unknown (daemon not reachable)"),
        )
        .hint("start the daemon, then re-run `crewdesk-hub doctor`"),
        Ok(value) => match value["version"].as_str() {
            Some(version) if version == client => Check::new(
                "version",
                Status::Pass,
                format!("client and daemon are both {client}"),
            ),
            Some(version) => Check::new(
                "version",
                Status::Warn,
                format!("client {client} differs from daemon {version}"),
            )
            .hint(
                "restart the hub so it runs the installed build (`crewdesk-hub kill-server` \
                 closes panes; save work first)",
            ),
            None => Check::new("version", Status::Warn, "daemon did not report a version")
                .hint("the daemon is older than this client; restart it after updating"),
        },
    }
}

pub fn check_paths(
    socket: &str,
    exe: Option<&Path>,
    paths: Result<(PathBuf, PathBuf), String>,
) -> Check {
    match paths {
        Ok((home, config)) => Check::new("paths", Status::Pass, format!("home {}", shown(&home)))
            .details(vec![
                format!("socket: {socket}"),
                format!("home: {}", shown(&home)),
                format!("config: {}", shown(&config)),
                format!(
                    "executable: {}",
                    exe.map_or("unavailable".into(), |p| p.display().to_string())
                ),
            ]),
        Err(error) => Check::new(
            "paths",
            Status::Fail,
            format!("cannot resolve paths: {error}"),
        )
        .hint("fix or unset the CREWDESK_* path overrides (CREWDESK_HOME, CREWDESK_CONFIG, ...)"),
    }
}

pub fn check_config(path: &Path) -> Check {
    if !path.exists() {
        return Check::new(
            "config",
            Status::Pass,
            format!("no config file at {}; built-in defaults apply", shown(path)),
        );
    }
    match crate::config::Config::load_from(path) {
        Ok(_) => Check::new("config", Status::Pass, format!("{} parses", shown(path))),
        Err(error) => Check::new(
            "config",
            Status::Fail,
            format!("{} does not load: {error}", shown(path)),
        )
        .hint(
            "fix the file (TOML syntax, option names and values) or move it aside to use defaults",
        ),
    }
}

pub fn check_shim(exe: Option<&Path>) -> Check {
    let name = if cfg!(windows) {
        "crewdesk-shim.exe"
    } else {
        "crewdesk-shim"
    };
    let Some(dir) = exe.and_then(Path::parent) else {
        return Check::new(
            "shim",
            Status::Warn,
            "cannot locate this executable's directory",
        );
    };
    let shim = dir.join(name);
    if shim.is_file() {
        Check::new(
            "shim",
            Status::Pass,
            format!("{name} found at {}", shim.display()),
        )
    } else {
        Check::new(
            "shim",
            Status::Warn,
            format!("{name} missing next to the hub ({})", dir.display()),
        )
        .hint("reinstall CrewDesk so crewdesk-shim sits beside crewdesk-hub; without it panes cannot inject hooks into claude/codex/agy")
    }
}

pub fn check_shim_dir(status: &crate::agent_inject::InjectionStatus) -> Check {
    let details = status.diagnostics.clone();
    match (&status.shim_dir, status.enabled) {
        (Some(dir), true) => {
            Check::new("shim_dir", Status::Pass, format!("shim dir ready: {dir}")).details(details)
        }
        (Some(dir), false) => Check::new(
            "shim_dir",
            Status::Warn,
            format!("shim dir {dir} is incomplete or its manifest is invalid"),
        )
        .hint("run `crewdesk-hub integration inject-prepare` to rebuild it")
        .details(details),
        (None, _) => Check::new("shim_dir", Status::Warn, "no shim dir materialised yet")
            .hint("run `crewdesk-hub integration inject-prepare` (the hub also does it when it spawns a pane)")
            .details(details),
    }
}

pub fn check_bundle(status: &crate::agent_inject::InjectionStatus) -> Check {
    match &status.bundle {
        Some(bundle) if Path::new(bundle).exists() => Check::new(
            "injection_bundle",
            Status::Pass,
            format!("injection bundle present: {bundle}"),
        ),
        Some(bundle) => Check::new(
            "injection_bundle",
            Status::Warn,
            format!("injection bundle missing: {bundle}"),
        )
        .hint("run `crewdesk-hub integration inject-prepare`"),
        None => Check::new(
            "injection_bundle",
            Status::Warn,
            "no injection bundle recorded yet",
        )
        .hint("run `crewdesk-hub integration inject-prepare`"),
    }
}

/// Resolve `name` on `path`, skipping `skip_dir` (the CrewDesk shim dir, which shadows the real CLI).
pub fn find_on_path(name: &str, path: &OsStr, skip_dir: Option<&Path>) -> Vec<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        std::iter::once(String::new())
            .chain(
                pathext
                    .split(';')
                    .filter(|e| !e.is_empty())
                    .map(str::to_lowercase),
            )
            .collect()
    } else {
        vec![String::new()]
    };
    let mut found = Vec::new();
    for dir in std::env::split_paths(path) {
        if skip_dir.is_some_and(|skip| same_dir(&dir, skip)) || is_crewdesk_shim_dir(&dir) {
            continue;
        }
        for ext in &exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() && !found.contains(&candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

/// Any CrewDesk shim dir (`<roaming>/crewdesk/shims/<id>`), including another install's, which
/// a parent CrewDesk pane may have put on PATH. Those wrap the real CLI and would hide it.
fn is_crewdesk_shim_dir(dir: &Path) -> bool {
    let norm = dir.to_string_lossy().replace('\\', "/").to_lowercase();
    norm.contains("/crewdesk/shims/")
}

/// A path for people: without the `\\?\` verbatim prefix that canonicalize adds on Windows.
fn shown(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase()
    };
    norm(a) == norm(b)
}

pub fn check_agent(agent: &str, path: &OsStr, shim_dir: Option<&Path>) -> Check {
    let id = format!("agent.{agent}");
    let found = find_on_path(agent, path, shim_dir);
    match found.split_first() {
        Some((first, rest)) => Check::new(&id, Status::Pass, format!("{agent} -> {}", first.display()))
            .details(rest.iter().map(|p| format!("also on PATH: {}", p.display())).collect()),
        None => Check::new(&id, Status::Warn, format!("{agent} not found on PATH"))
            .hint(format!(
                "install {agent} and make sure its directory is on PATH; ignore this if you do not use it"
            )),
    }
}

pub fn check_environment(hazards: &Value) -> Check {
    let list = hazards.as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Check::new(
            "environment",
            Status::Pass,
            "no color/terminal environment hazards",
        );
    }
    let lines: Vec<String> = list
        .iter()
        .map(|item| {
            let name = item["name"].as_str().unwrap_or("?");
            let value = item["value"].as_str().unwrap_or("");
            match name {
                "NO_COLOR" => {
                    "NO_COLOR is set: colors are off for CrewDesk chrome (panes get it removed)"
                        .to_string()
                }
                "TERM" => format!("TERM={value}: a dumb terminal cannot draw the full-screen UI"),
                other => format!("{other}={value}: color output is disabled"),
            }
        })
        .collect();
    Check::new(
        "environment",
        Status::Warn,
        format!(
            "{} environment hazard(s): {}",
            lines.len(),
            list.iter()
                .filter_map(|i| i["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
    .hint("unset the variable (or set TERM=xterm-256color) in the shell that launches CrewDesk")
    .details(lines)
}

/// Spawn `<exe> mcp serve` and run initialize + tools/list over stdio.
/// Returns (server version, tool count) or why it failed.
pub fn mcp_selftest(exe: &Path, timeout: Duration) -> Result<(String, usize), String> {
    let mut command = std::process::Command::new(exe);
    command
        .args(["mcp", "serve"])
        .env_remove("CREWDESK_PANE_ID")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot spawn {}: {e}", exe.display()))?;
    let result = (|| {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let requests = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"crewdesk-doctor","version":env!("CARGO_PKG_VERSION")}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        ];
        for request in requests {
            writeln!(stdin, "{request}").map_err(|e| format!("write failed: {e}"))?;
        }
        stdin.flush().map_err(|e| format!("write failed: {e}"))?;
        let deadline = Instant::now() + timeout;
        let (mut version, mut tools) = (None, None);
        while version.is_none() || tools.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = rx.recv_timeout(left).map_err(|_| {
                format!(
                    "no reply to {} within {} ms",
                    if version.is_none() {
                        "initialize"
                    } else {
                        "tools/list"
                    },
                    timeout.as_millis()
                )
            })?;
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                return Err(format!(
                    "server wrote a non-JSON line on stdout: {}",
                    line.chars().take(80).collect::<String>()
                ));
            };
            if let Some(error) = reply.get("error") {
                return Err(format!("server returned an error: {error}"));
            }
            match reply["id"].as_i64() {
                Some(1) => {
                    version = Some(
                        reply["result"]["serverInfo"]["version"]
                            .as_str()
                            .ok_or("initialize reply has no serverInfo.version")?
                            .to_string(),
                    )
                }
                Some(2) => {
                    tools = Some(
                        reply["result"]["tools"]
                            .as_array()
                            .ok_or("tools/list reply has no tools array")?
                            .len(),
                    )
                }
                _ => {}
            }
        }
        Ok((version.unwrap_or_default(), tools.unwrap_or_default()))
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

pub fn check_mcp(result: Result<(String, usize), String>) -> Check {
    match result {
        Ok((version, 0)) => Check::new("mcp", Status::Warn, format!("mcp serve {version} answered but lists no tools"))
            .hint("reinstall CrewDesk; the MCP tool list is empty"),
        Ok((version, tools)) => Check::new(
            "mcp",
            Status::Pass,
            format!("mcp serve {version}: initialize ok, {tools} tools listed"),
        ),
        Err(error) => Check::new("mcp", Status::Fail, format!("MCP self-test failed: {error}"))
            .hint("run `crewdesk-hub mcp serve` by hand and type a JSON-RPC initialize line; reinstall CrewDesk if it exits at once"),
    }
}

/// Whether agents started OUTSIDE CrewDesk panes can reach CrewDesk's MCP server. Panes get it
/// injected at launch, so a missing registration is information, never a warning: it is `skip`
/// with the fix command as a hint, and doctor stays green. Read-only.
pub fn check_mcp_registered(found: &crate::mcp::registered::Detection) -> Check {
    use crate::mcp::registered::Detection;
    match found {
        Detection::Registered { places } => Check::new(
            "mcp_registered",
            Status::Pass,
            format!("crewdesk MCP server is registered in {}", places.join(", ")),
        ),
        Detection::Missing {
            claude,
            codex,
            checked,
            unreadable,
        } => {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
                .unwrap_or_else(|_| "crewdesk-hub".into());
            let hint = format!(
                "only needed for agents you start outside CrewDesk panes; {}",
                crate::mcp::registered::fix_hint(*claude, *codex, &exe)
            );
            let mut details: Vec<String> =
                checked.iter().map(|c| format!("checked: {c}")).collect();
            details.extend(unreadable.iter().map(|u| format!("unreadable: {u}")));
            Check::new(
                "mcp_registered",
                Status::Skip,
                "not registered for agents started outside CrewDesk (panes get it automatically)",
            )
            .hint(hint)
            .details(details)
        }
        Detection::NoConfig { unreadable } => Check::new(
            "mcp_registered",
            Status::Skip,
            "no Claude Code or Codex configuration found to inspect",
        )
        .details(
            unreadable
                .iter()
                .map(|u| format!("unreadable: {u}"))
                .collect(),
        ),
    }
}

/// A crash younger than this keeps the `crashes` check at warn.
const CRASH_RECENT_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Records listed in the text report; JSON `records` has them all.
const CRASH_LINES: usize = 5;

/// Panics recorded by the CrewDesk processes of this home (see `crate::crash`).
pub fn check_crashes(dir: &Path, now_ms: u64) -> Check {
    let records = match crate::crash::records(dir) {
        Ok(records) => records,
        Err(error) => {
            return Check::new(
                "crashes",
                Status::Warn,
                format!("cannot read {}: {error}", shown(dir)),
            );
        }
    };
    let recent = |time_unix_ms: u64| now_ms.saturating_sub(time_unix_ms) <= CRASH_RECENT_MS;
    let crashes: Vec<_> = records.iter().filter(|r| !r.handled).collect();
    let new = crashes.iter().filter(|r| recent(r.time_unix_ms)).count();
    let handled = records.len() - crashes.len();
    let mut check = match crashes.first() {
        Some(newest) if new > 0 => Check::new(
            "crashes",
            Status::Warn,
            format!(
                "{new} crash record(s) in the last 7 days, {handled} handled panic(s); newest crash {}",
                crate::crash::utc(newest.time_unix_ms)
            ),
        )
        .hint(format!(
            "read {}; records stay on this machine, delete the files in {} to clear this warning",
            shown(&newest.path),
            shown(dir)
        )),
        _ if records.is_empty() => Check::new(
            "crashes",
            Status::Pass,
            format!("no crash records in {}", shown(dir)),
        ),
        _ => Check::new(
            "crashes",
            Status::Pass,
            format!(
                "no crash in the last 7 days; {} older crash record(s), {handled} handled panic(s) in {}",
                crashes.len(),
                shown(dir)
            ),
        ),
    };
    let kind = |handled| if handled { "handled panic" } else { "crash" };
    check.details = records
        .iter()
        .take(CRASH_LINES)
        .map(|r| {
            let message: String = r
                .message
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(160)
                .collect();
            format!(
                "{} {} in {} thread '{}' at {}: {message} ({})",
                crate::crash::utc(r.time_unix_ms),
                kind(r.handled),
                r.role,
                r.thread,
                r.location,
                shown(&r.path)
            )
        })
        .collect();
    check.pinned = records.iter().any(|r| recent(r.time_unix_ms));
    check.records = Some(
        records
            .iter()
            .map(|r| {
                json!({
                    "path": shown(&r.path),
                    "time": crate::crash::utc(r.time_unix_ms),
                    "time_unix_ms": r.time_unix_ms,
                    "handled": r.handled,
                    "version": r.version,
                    "role": r.role,
                    "thread": r.thread,
                    "location": r.location,
                    "message": r.message,
                })
            })
            .collect(),
    );
    check
}

// ------------------------------------------------------------------ orchestration and output

/// Everything the real run gathers; tests build their own.
pub struct Gathered {
    pub daemon: Result<Value, String>,
    pub checks: Vec<Check>,
}

pub fn gather() -> Gathered {
    let socket = crate::ipc::base_name();
    let exe = std::env::current_exe().ok();
    let daemon = query_daemon();
    let runtime = crate::brand::paths().map_err(|e| e.to_string());
    let mut checks = vec![
        check_daemon(&daemon, &socket),
        check_version(&daemon, env!("CARGO_PKG_VERSION")),
        check_paths(
            &socket,
            exe.as_deref(),
            runtime
                .as_ref()
                .map(|p| (p.home.clone(), p.config.clone()))
                .map_err(Clone::clone),
        ),
    ];
    let Ok(paths) = runtime else {
        return Gathered { daemon, checks };
    };
    checks.push(check_config(&paths.config));
    let status = crate::agent_inject::status(&paths.home);
    checks.push(check_shim(exe.as_deref()));
    checks.push(check_shim_dir(&status));
    checks.push(check_bundle(&status));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let shim_dir = status.shim_dir.as_deref().map(Path::new);
    for agent in ["claude", "codex", "agy"] {
        checks.push(check_agent(agent, &path, shim_dir));
    }
    checks.push(match &exe {
        Some(exe) => check_mcp(mcp_selftest(exe, Duration::from_secs(5))),
        None => check_mcp(Err("cannot locate this executable".into())),
    });
    checks.push(check_mcp_registered(&crate::mcp::registered::detect(
        &crate::mcp::registered::Locations::from_env(),
    )));
    checks.push(check_environment(&snapshot()["environment_hazards"]));
    checks.push(check_crashes(
        &paths.home.join(crate::crash::DIR_NAME),
        crate::crash::now_ms(),
    ));
    Gathered { daemon, checks }
}

/// The `result` object: the daemon's own diagnostics (when reachable) plus `ok` and `checks`.
pub fn result_json(daemon: &Result<Value, String>, checks: &[Check]) -> Value {
    let mut value = match daemon {
        Ok(value) if value.is_object() => value.clone(),
        _ => json!({}),
    };
    value["client_executable"] =
        serde_json::to_value(std::env::current_exe().ok()).unwrap_or(Value::Null);
    value["client_version"] = env!("CARGO_PKG_VERSION").into();
    value["client_socket"] = crate::ipc::base_name().into();
    value["ok"] = ok(checks).into();
    value["checks"] = checks.iter().map(Check::to_json).collect();
    value
}

fn marker(status: Status, unicode: bool) -> &'static str {
    match (status, unicode) {
        (Status::Pass, true) => "\u{2713}",
        (Status::Warn, true) => "!",
        (Status::Fail, true) => "\u{2717}",
        (Status::Skip, true) => "-",
        (Status::Pass, false) => "[ok]",
        (Status::Warn, false) => "[!!]",
        (Status::Fail, false) => "[xx]",
        (Status::Skip, false) => "[--]",
    }
}

pub fn render_table(checks: &[Check], unicode: bool, verbose: bool) -> String {
    let width = checks.iter().map(|c| c.id.len()).max().unwrap_or(0);
    let mut out = String::new();
    for check in checks {
        out.push_str(&format!(
            "  {:<4} {:<width$}  {}\n",
            marker(check.status, unicode),
            check.id,
            check.summary
        ));
        if let Some(hint) = &check.hint
            && check.status != Status::Pass
        {
            out.push_str(&format!("       {:<width$}  fix: {hint}\n", ""));
        }
        if verbose || check.pinned {
            for detail in &check.details {
                out.push_str(&format!("       {:<width$}  - {detail}\n", ""));
            }
        }
    }
    let count = |status| checks.iter().filter(|c| c.status == status).count();
    out.push_str(&format!(
        "\n{} passed, {} warning(s), {} failed\n",
        count(Status::Pass),
        count(Status::Warn),
        count(Status::Fail)
    ));
    let skipped = count(Status::Skip);
    if skipped > 0 {
        out.push_str(&format!("{skipped} skipped\n"));
    }
    out
}

fn print_daemon_details(value: &Value) {
    println!(
        "Client {} / daemon {} (PID {})",
        env!("CARGO_PKG_VERSION"),
        value["version"].as_str().unwrap_or("unavailable"),
        value["pid"]
    );
    println!(
        "Client executable: {}",
        std::env::current_exe().map_or("unavailable".into(), |p| p.display().to_string())
    );
    println!("Socket: {}", crate::ipc::base_name());
    println!(
        "Daemon executable: {}",
        value["executable"].as_str().unwrap_or("unavailable")
    );
    println!(
        "Daemon start (Unix milliseconds): {}",
        value["started_at_unix_ms"]
    );
    println!(
        "Daemon environment hazards: {}",
        value["environment_hazards"]
    );
    println!(
        "Pane colors: {}",
        value["pane_color_policy"].as_str().unwrap_or("unavailable")
    );
    println!(
        "Chrome colors: {}",
        value["chrome_color_policy"]
            .as_str()
            .unwrap_or("unavailable")
    );
}

/// Returns the process exit code: 0 when no check failed, 1 otherwise.
pub fn run(args: &[String]) -> anyhow::Result<i32> {
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--help" | "-h" | "help"))
    {
        println!("{HELP}\n\n{DETAIL_HELP}");
        return Ok(0);
    }
    let (mut json_out, mut verbose) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--json" => json_out = true,
            "--verbose" | "-v" => verbose = true,
            _ => return Err(crate::cli_error::usage(format!("usage: {HELP}"))),
        }
    }
    let Gathered { daemon, checks } = gather();
    if json_out {
        println!("{}", json!({"result": result_json(&daemon, &checks)}));
    } else {
        println!("CrewDesk doctor (client {})\n", env!("CARGO_PKG_VERSION"));
        print!(
            "{}",
            render_table(&checks, crate::cli_tty::use_unicode(), verbose)
        );
        if let Ok(value) = &daemon {
            println!();
            print_daemon_details(value);
        }
    }
    Ok(if ok(&checks) { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down() -> Result<Value, String> {
        Err("server not running".into())
    }

    #[test]
    fn daemon_down_fails_with_a_hint_and_still_valid_json() {
        let checks = vec![
            check_daemon(&down(), "s.sock"),
            check_version(&down(), "1.0.0"),
        ];
        assert!(!ok(&checks));
        assert_eq!(checks[0].status, Status::Fail);
        assert!(
            checks[0]
                .hint
                .as_deref()
                .unwrap()
                .contains("crewdesk-hub new -d")
        );
        let value = result_json(&down(), &checks);
        assert_eq!(value["ok"], false);
        let list = value["checks"].as_array().unwrap();
        assert_eq!(list[0]["id"], "daemon");
        assert_eq!(list[0]["status"], "fail");
        assert!(list[0]["hint"].is_string());
        serde_json::from_str::<Value>(&json!({"result": value}).to_string()).unwrap();
    }

    #[test]
    fn a_daemon_that_never_answers_times_out_as_a_failed_check() {
        let started = Instant::now();
        let daemon: Result<Value, String> = with_timeout(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_secs(5));
            Ok(json!({}))
        });
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "must not wait for the worker"
        );
        assert_eq!(daemon.as_ref().unwrap_err(), DAEMON_TIMEOUT_ERROR);
        let check = check_daemon(&daemon, "s.sock");
        assert_eq!(check.status, Status::Fail);
        assert!(check.summary.contains("did not answer within 5 s"));
        assert!(check.hint.as_deref().unwrap().contains("not responding"));
        // A quick answer still passes through.
        let quick = with_timeout(Duration::from_secs(5), || Ok::<_, String>(1));
        assert_eq!(quick, Ok(1));
    }

    #[test]
    fn version_match_and_mismatch() {
        let daemon = Ok(json!({"version": "1.0.0", "pid": 7}));
        assert_eq!(check_version(&daemon, "1.0.0").status, Status::Pass);
        let other = check_version(&daemon, "1.1.0");
        assert_eq!(other.status, Status::Warn);
        assert!(other.hint.is_some());
        assert_eq!(check_daemon(&daemon, "s").status, Status::Pass);
    }

    #[test]
    fn config_checks_missing_valid_and_broken_files() {
        let dir = std::env::temp_dir().join(format!("crewdesk-doctor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(check_config(&dir.join("absent.toml")).status, Status::Pass);
        let good = dir.join("good.toml");
        std::fs::write(&good, "").unwrap();
        assert_eq!(check_config(&good).status, Status::Pass);
        let bad = dir.join("bad.toml");
        std::fs::write(&bad, "this is [not toml").unwrap();
        let check = check_config(&bad);
        assert_eq!(check.status, Status::Fail);
        assert!(check.hint.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Doctor hides Windows verbatim drive syntax and recognizes shim
        /// directories across slash and case variants (2650c53).
        #[test]
        fn prop_doctor_path_display_and_shim_match_are_portable(
            prefix in "[a-zA-Z]{1,12}",
            folder in "[a-z0-9字]{1,18}",
            slash in prop::sample::select(vec!['/', '\\']),
        ) {
            let path = format!(r"C:\{prefix}\{folder}");
            prop_assert_eq!(shown(Path::new(&format!(r"\\?\{path}"))), path);
            let shim = format!("C:{slash}{prefix}{slash}CrewDesk{slash}SHIMS{slash}{folder}");
            let ordinary = format!("C:{slash}{prefix}{slash}CrewDesk{slash}tools{slash}{folder}");
            prop_assert!(is_crewdesk_shim_dir(Path::new(&shim)));
            prop_assert!(!is_crewdesk_shim_dir(Path::new(&ordinary)));
        }
    }

    #[test]
    fn agents_resolve_on_path_and_skip_the_shim_dir() {
        let root =
            std::env::temp_dir().join(format!("crewdesk-doctor-path-{}", std::process::id()));
        let (real, shim) = (root.join("real"), root.join("shim"));
        std::fs::create_dir_all(&real).unwrap();
        std::fs::create_dir_all(&shim).unwrap();
        let file = if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        };
        std::fs::write(real.join(file), "").unwrap();
        std::fs::write(shim.join(file), "").unwrap();
        let path = std::env::join_paths([&shim, &real]).unwrap();
        let check = check_agent("claude", &path, Some(&shim));
        assert_eq!(check.status, Status::Pass);
        assert!(check.summary.contains("real"), "{}", check.summary);
        let missing = check_agent("codex", &path, Some(&shim));
        assert_eq!(missing.status, Status::Warn);
        assert!(missing.hint.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn table_has_markers_hints_and_ascii_fallback() {
        let checks = vec![
            Check::new("daemon", Status::Fail, "down").hint("start it"),
            Check::new("config", Status::Pass, "fine").details(vec!["x".into()]),
            Check::new("shim", Status::Warn, "missing").hint("reinstall"),
        ];
        let ascii = render_table(&checks, false, false);
        assert!(ascii.contains("[xx] daemon  down"), "{ascii}");
        assert!(ascii.contains("[ok] config  fine"), "{ascii}");
        assert!(ascii.contains("fix: start it") && ascii.contains("fix: reinstall"));
        assert!(!ascii.contains("- x"));
        assert!(render_table(&checks, false, true).contains("- x"));
        let fancy = render_table(&checks, true, false);
        assert!(fancy.contains('\u{2713}') && fancy.contains('\u{2717}'));
        assert!(ascii.contains("1 passed, 1 warning(s), 1 failed"));
    }

    #[test]
    fn environment_hazards_become_readable_lines() {
        let check = check_environment(
            &json!([{"name":"NO_COLOR","value":"set"},{"name":"TERM","value":"dumb"}]),
        );
        assert_eq!(check.status, Status::Warn);
        assert_eq!(check.details.len(), 2);
        assert!(check.details[0].contains("NO_COLOR is set"));
        assert_eq!(check_environment(&json!([])).status, Status::Pass);
    }

    #[test]
    fn mcp_registration_is_pass_or_skip_and_never_fails() {
        use crate::mcp::registered::Detection;
        let pass = check_mcp_registered(&Detection::Registered {
            places: vec!["Codex (x)".into()],
        });
        assert_eq!(pass.status, Status::Pass);
        let warn = check_mcp_registered(&Detection::Missing {
            claude: true,
            codex: true,
            checked: vec!["Claude Code (a)".into()],
            unreadable: vec![],
        });
        assert_eq!(warn.status, Status::Skip);
        assert!(warn.summary.contains("outside CrewDesk"));
        let hint = warn.hint.as_deref().unwrap();
        assert!(hint.contains("claude mcp add crewdesk --") && hint.contains("--client codex"));
        let skip = check_mcp_registered(&Detection::NoConfig { unreadable: vec![] });
        assert_eq!(skip.status, Status::Skip);
        assert!(ok(&[pass, warn, skip.clone()]));
        let table = render_table(&[skip], false, false);
        assert!(
            table.contains("[--] mcp_registered") && table.contains("1 skipped"),
            "{table}"
        );
        assert!(!table.contains("fix:"));
    }

    #[test]
    fn mcp_selftest_failure_is_a_fail_and_zero_tools_a_warning() {
        assert_eq!(check_mcp(Err("boom".into())).status, Status::Fail);
        assert_eq!(check_mcp(Ok(("1".into(), 0))).status, Status::Warn);
        assert_eq!(check_mcp(Ok(("1".into(), 4))).status, Status::Pass);
        let missing = mcp_selftest(
            Path::new("definitely-not-a-real-binary"),
            Duration::from_millis(200),
        );
        assert!(missing.is_err());
    }

    #[test]
    fn crashes_warn_only_for_recent_unhandled_records_and_show_their_paths() {
        let dir =
            std::env::temp_dir().join(format!("crewdesk-doctor-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let day = 24 * 60 * 60 * 1000;
        let now = 100 * day;
        let empty = check_crashes(&dir, now);
        assert_eq!(empty.status, Status::Pass);
        assert!(
            empty.summary.contains("no crash records"),
            "{}",
            empty.summary
        );
        std::fs::create_dir_all(&dir).unwrap();
        let put = |prefix: &str, at: u64, message: &str| {
            let name = format!("{prefix}-{at:013}-1-0000.json");
            let record =
                json!({"role": "hub", "thread": "t", "location": "a.rs:1:1", "message": message});
            std::fs::write(dir.join(&name), record.to_string()).unwrap();
            name
        };
        put("handled", now, "survived");
        put("crash", now - 8 * day, "long ago");
        let old = check_crashes(&dir, now);
        assert_eq!(old.status, Status::Pass);
        assert!(
            old.summary.contains("1 older crash record(s), 1 handled"),
            "{}",
            old.summary
        );
        assert!(render_table(&[old], false, false).contains("handled panic in hub"));
        let name = put("crash", now - day, "first line\nsecond line");
        let check = check_crashes(&dir, now);
        assert_eq!(check.status, Status::Warn);
        assert!(
            ok(std::slice::from_ref(&check)),
            "a crash record never fails doctor"
        );
        let table = render_table(std::slice::from_ref(&check), false, false);
        assert!(table.contains(&name), "{table}");
        assert!(table.contains("first line") && !table.contains("second line"));
        let value = check.to_json();
        assert_eq!(value["records"].as_array().unwrap().len(), 3);
        assert_eq!(value["records"][0]["handled"], true);
        assert!(
            value["records"][1]["path"]
                .as_str()
                .unwrap()
                .contains(&name)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_rejects_unknown_flags_and_prints_help() {
        let err = run(&["--bogus".into()]).unwrap_err();
        assert_eq!(crate::cli_error::exit_code(&err), 2);
        for flag in ["help", "--help", "-h"] {
            assert_eq!(run(&[flag.into()]).unwrap(), 0);
        }
    }
}
