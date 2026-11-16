//! `crewdesk-shim`: copied by the hub as `claude.exe`, `codex.exe` and `agy.exe` into a
//! per-version shim directory that is placed first on CrewDesk pane PATHs only.
//!
//! It finds the real CLI further down PATH and runs it with inherited stdio. Inside a
//! CrewDesk pane, for agent sessions only, it prepends CrewDesk's own per-session flags read
//! from `CREWDESK_INJECT_MANIFEST`. It never writes any file and never reads stdin.
#[path = "shim_core.rs"]
#[allow(dead_code)]
mod shim_core;

use shim_core::{Decision, Manifest};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Plan {
    program: PathBuf,
    args: Vec<OsString>,
    env: Vec<(String, String)>,
    injected: bool,
    reason: String,
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Why this invocation is not injected, or the manifest rule to apply.
fn injection_rule(agent: &str, args: &[OsString]) -> Result<shim_core::AgentRule, String> {
    if env_set(shim_core::INJECTED_ENV) {
        return Err("already inside an injected CrewDesk session".into());
    }
    if !env_set(shim_core::PANE_ENV) {
        return Err("not inside a CrewDesk pane".into());
    }
    if env_set(shim_core::NO_INJECT_ENV) {
        return Err("CREWDESK_NO_INJECT is set".into());
    }
    let path = std::env::var_os(shim_core::MANIFEST_ENV).ok_or("no injection manifest")?;
    let text = std::fs::read_to_string(&path).map_err(|_| "injection manifest unreadable")?;
    let manifest = Manifest::parse(&text).ok_or("injection manifest invalid")?;
    let rule = manifest
        .agents
        .get(agent)
        .cloned()
        .ok_or("agent not in manifest")?;
    let words: Option<Vec<String>> = args.iter().map(|a| a.to_str().map(str::to_owned)).collect();
    let words = words.ok_or("non-UTF-8 argument")?;
    match shim_core::classify(&rule, &words) {
        Decision::Inject => Ok(rule),
        Decision::Passthrough(why) => Err(why.into()),
    }
}

fn plan(agent: &str, real: PathBuf, args: Vec<OsString>, path: &std::ffi::OsStr) -> Plan {
    let passthrough = |program: PathBuf, args: Vec<OsString>, reason: String| Plan {
        program,
        args,
        env: Vec::new(),
        injected: false,
        reason,
    };
    let rule = match injection_rule(agent, &args) {
        Ok(rule) => rule,
        Err(reason) => return passthrough(real, args, reason),
    };
    let mut env: Vec<(String, String)> = rule.env.into_iter().collect();
    env.push((shim_core::INJECTED_ENV.into(), "1".into()));
    let prepend = rule.prepend_args.into_iter().map(OsString::from);
    if shim_core::is_batch(&real) {
        // npm wrapper: run node with the script directly so the flags reach the CLI.
        let dir = real.parent().map(Path::to_path_buf).unwrap_or_default();
        let script = std::fs::read_to_string(&real)
            .ok()
            .and_then(|text| shim_core::npm_script(&text, &dir))
            .filter(|script| script.is_file());
        let node = shim_core::npm_node(&dir, path);
        return match (node, script) {
            (Some(node), Some(script)) => Plan {
                program: node,
                args: std::iter::once(script.into_os_string())
                    .chain(prepend)
                    .chain(args)
                    .collect(),
                env,
                injected: true,
                reason: "agent session (npm wrapper)".into(),
            },
            _ => passthrough(real, args, "unrecognised batch wrapper".into()),
        };
    }
    Plan {
        program: real,
        args: prepend.chain(args).collect(),
        env,
        injected: true,
        reason: "agent session".into(),
    }
}

#[cfg(windows)]
fn contain_children() {
    use windows_sys::Win32::Foundation::TRUE;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe extern "system" fn ignore(_ctrl: u32) -> windows_sys::core::BOOL {
        // The child shares this console and handles Ctrl+C itself; the shim just waits.
        TRUE
    }
    // SAFETY: registers a static handler function that only returns a constant.
    unsafe {
        SetConsoleCtrlHandler(Some(ignore), TRUE);
    }
    // SAFETY: an anonymous job whose handle stays open (leaked) for the shim's lifetime, so
    // closing it at exit kills the child tree. Failures leave the process unconfined.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
        {
            return;
        }
        AssignProcessToJobObject(job, GetCurrentProcess());
    }
}

#[cfg(not(windows))]
fn contain_children() {}

fn json_str(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

fn main() {
    let exe = std::env::current_exe().unwrap_or_default();
    let agent = exe
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let own_dir = exe.parent().map(Path::to_path_buf);
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if agent.is_empty() || agent == "crewdesk-shim" {
        eprintln!(
            "crewdesk-shim: run me as claude.exe, codex.exe or agy.exe (CrewDesk pane PATH shim)"
        );
        std::process::exit(2);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let Some(real) = shim_core::resolve_real(&agent, own_dir.as_deref(), &path, &pathext) else {
        eprintln!(
            "crewdesk-shim: cannot find the real `{agent}` on PATH (CrewDesk shim directories are skipped)"
        );
        std::process::exit(127);
    };
    let plan = plan(&agent, real, args, &path);
    if env_set(shim_core::DRY_RUN_ENV) {
        let argv: Vec<String> = std::iter::once(plan.program.as_os_str())
            .chain(plan.args.iter().map(OsString::as_os_str))
            .map(|a| json_str(&a.to_string_lossy()))
            .collect();
        let env: Vec<String> = plan
            .env
            .iter()
            .map(|(k, v)| format!("{}:{}", json_str(k), json_str(v)))
            .collect();
        println!(
            "{{\"agent\":{},\"injected\":{},\"reason\":{},\"argv\":[{}],\"env\":{{{}}}}}",
            json_str(&agent),
            plan.injected,
            json_str(&plan.reason),
            argv.join(","),
            env.join(",")
        );
        return;
    }
    contain_children();
    let mut command = Command::new(&plan.program);
    command.args(&plan.args);
    for (key, value) in &plan.env {
        command.env(key, value);
    }
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!(
                "crewdesk-shim: cannot start {}: {error}",
                plan.program.display()
            );
            std::process::exit(126);
        }
    }
}
