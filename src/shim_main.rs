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

/// How to start the real CLI, before any injection decision.
enum Launcher {
    /// A native executable: run it directly.
    Direct(PathBuf),
    /// A recognised npm `cmd-shim` wrapper: run node with its script directly. This avoids
    /// cmd.exe quoting for every invocation, injected or not.
    Node { node: PathBuf, script: PathBuf },
    /// Any other batch file: run through cmd.exe, never injected.
    Batch(PathBuf),
}

fn launcher(real: PathBuf, path: &std::ffi::OsStr) -> Launcher {
    if !shim_core::is_batch(&real) {
        return Launcher::Direct(real);
    }
    let dir = real.parent().map(Path::to_path_buf).unwrap_or_default();
    let script = std::fs::read_to_string(&real)
        .ok()
        .and_then(|text| shim_core::npm_script(&text, &dir))
        .filter(|script| script.is_file());
    match (shim_core::npm_node(&dir, path), script) {
        (Some(node), Some(script)) => Launcher::Node { node, script },
        _ => Launcher::Batch(real),
    }
}

fn plan(agent: &str, real: PathBuf, args: Vec<OsString>, path: &std::ffi::OsStr) -> Plan {
    let launcher = launcher(real, path);
    let decision = injection_rule(agent, &args);
    let (rule, reason) = match (&launcher, decision) {
        (Launcher::Batch(_), Ok(_)) => (None, "unrecognised batch wrapper".to_string()),
        (Launcher::Node { .. }, Ok(rule)) => (Some(rule), "agent session (npm wrapper)".into()),
        (_, Ok(rule)) => (Some(rule), "agent session".into()),
        (_, Err(reason)) => (None, reason),
    };
    let mut env = Vec::new();
    let mut prepend = Vec::new();
    if let Some(rule) = rule {
        env = rule.env.into_iter().collect();
        env.push((shim_core::INJECTED_ENV.to_string(), "1".to_string()));
        prepend = rule.prepend_args.into_iter().map(OsString::from).collect();
    }
    let injected = !prepend.is_empty();
    let (program, base) = match launcher {
        Launcher::Direct(program) | Launcher::Batch(program) => (program, Vec::new()),
        Launcher::Node { node, script } => (node, vec![script.into_os_string()]),
    };
    Plan {
        program,
        args: base.into_iter().chain(prepend).chain(args).collect(),
        env,
        injected,
        reason,
    }
}

/// The child's process handle, for the console-close handler (0 = none yet).
#[cfg(windows)]
static CHILD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[cfg(windows)]
unsafe extern "system" fn on_console_event(ctrl: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if ctrl == CTRL_C_EVENT || ctrl == CTRL_BREAK_EVENT {
        // The child shares this console and handles Ctrl+C itself; the shim just waits.
        return 1;
    }
    // Close/logoff/shutdown: give the child its own chance to finish before the system
    // ends this process (and, through the job, whatever the child left behind).
    let child = CHILD.load(std::sync::atomic::Ordering::SeqCst);
    if child != 0 {
        // SAFETY: the handle stays open for the shim's lifetime once published.
        unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(child as _, 4500);
        }
    }
    0
}

/// Kill-on-close job for the shim and its child tree while the child runs.
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn limits(&self, flags: u32) -> bool {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        // SAFETY: a zeroed limit structure is valid; only LimitFlags is set.
        unsafe {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = flags;
            SetInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) != 0
        }
    }

    /// After a normal child exit: leftovers (dev servers, daemons) survive, as unshimmed.
    fn release(&self) {
        self.limits(windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_BREAKAWAY_OK);
    }
}

#[cfg(windows)]
fn contain_children() -> Option<Job> {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: registers a static handler function.
    unsafe {
        SetConsoleCtrlHandler(Some(on_console_event), 1);
    }
    // SAFETY: an anonymous job whose handle stays open for the shim's lifetime, so an
    // abnormal shim exit kills the child tree. Failures leave the process unconfined.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let job = Job(job);
        if !job.limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK) {
            return None;
        }
        if AssignProcessToJobObject(job.0, GetCurrentProcess()) == 0 {
            return None;
        }
        Some(job)
    }
}

/// cmd.exe fallback for a batch file whose arguments the std batch launcher refuses.
#[cfg(windows)]
fn cmd_fallback(batch: &Path, args: &[OsString]) -> Command {
    use std::os::windows::process::CommandExt;
    let quote = |s: &std::ffi::OsStr| format!("\"{}\"", s.to_string_lossy().replace('"', "\"\""));
    let mut line = quote(batch.as_os_str());
    for arg in args {
        line.push(' ');
        line.push_str(&quote(arg));
    }
    let mut command = Command::new(std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into()));
    command.raw_arg(format!("/d /s /c \"{line}\""));
    command
}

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
    #[cfg(windows)]
    let job = contain_children();
    let build = |command: &mut Command| {
        for (key, value) in &plan.env {
            command.env(key, value);
        }
    };
    let mut command = Command::new(&plan.program);
    command.args(&plan.args);
    build(&mut command);
    let spawned = match command.spawn() {
        #[cfg(windows)]
        Err(error)
            if error.kind() == std::io::ErrorKind::InvalidInput
                && shim_core::is_batch(&plan.program) =>
        {
            let mut fallback = cmd_fallback(&plan.program, &plan.args);
            build(&mut fallback);
            fallback.spawn()
        }
        other => other,
    };
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            eprintln!(
                "crewdesk-shim: cannot start {}: {error}",
                plan.program.display()
            );
            std::process::exit(126);
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        CHILD.store(
            child.as_raw_handle() as isize,
            std::sync::atomic::Ordering::SeqCst,
        );
    }
    let code = match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 1,
    };
    #[cfg(windows)]
    if let Some(job) = &job {
        job.release();
    }
    std::process::exit(code);
}
