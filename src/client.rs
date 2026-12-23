use crate::i18n::{Lang, tr, trf};
use crate::ipc;
use crate::proto::{ClientMsg, Command, ServerMsg, read_msg, write_msg};
use anyhow::{Result, anyhow};
use crossterm::{event, execute, terminal};
use interprocess::local_socket::{Stream, prelude::*};
use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Language of client-side text (CLI help, connection and exit messages): `CREWDESK_LANG`
/// (`en` | `zh-TW`) when set, otherwise the detected locale. The attached TUI keeps using the
/// `lang` config option through each client's detected locale.
pub fn lang() -> Lang {
    lang_for(
        crate::brand::env_var("LANG").ok().as_deref(),
        Lang::detect(),
    )
}

fn lang_for(override_value: Option<&str>, detected: Option<Lang>) -> Lang {
    Lang::resolve(
        override_value.filter(|v| !v.is_empty()).unwrap_or("auto"),
        detected,
    )
}

/// Client-side text for the reason the TUI ended with. The server sends English reasons
/// (`exited`, `detached (from session X)`); this client adds its own (`connection lost`,
/// `server exited`, `error: ...`). Unknown reasons are printed unchanged.
fn exit_text(lang: Lang, reason: &str) -> String {
    if let Some(session) = reason
        .strip_prefix("detached (from session ")
        .and_then(|s| s.strip_suffix(')'))
    {
        return trf(lang, "cli.exit.detached", &[("session", &session)]);
    }
    match reason {
        "exited" => tr(lang, "cli.exit.exited").to_string(),
        "connection lost" => tr(lang, "cli.exit.connection_lost").to_string(),
        "server exited" => tr(lang, "cli.exit.server_exited").to_string(),
        other => match other.strip_prefix("error: ") {
            Some(msg) => trf(lang, "cli.exit.error", &[("msg", &msg)]),
            None => other.to_string(),
        },
    }
}

fn spawn_server() -> Result<()> {
    let exe = crate::brand::cli_executable()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("__server")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // std spawns with bInheritHandles=TRUE, so the server would inherit our own
        // stdin/stdout/stderr if they are inheritable (e.g. pipes from a script),
        // keeping them open forever. Make them non-inheritable first.
        unsafe {
            use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
            use windows_sys::Win32::System::Console::{
                GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
            };
            for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                let handle = GetStdHandle(h);
                if !handle.is_null() {
                    SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        cmd.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    crate::brand::configure_child(&mut cmd)?;
    cmd.spawn()?;
    Ok(())
}

/// `lang` translates the connection errors. The JSON API passes `Lang::En` (its messages stay
/// English).
pub fn connect(start: bool, lang: Lang) -> Result<Stream> {
    match ipc::connect() {
        Ok(s) => Ok(s),
        Err(e) if !start || !ipc::server_is_absent(&e) => {
            let mut failure = ipc::connection_error(&ipc::base_name(), &e);
            if ipc::server_is_absent(&e) {
                failure.message = trf(lang, "cli.err.no_server", &[("err", &e)]);
            }
            Err(failure.into())
        }
        Err(_) => {
            spawn_server()?;
            let t = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                match ipc::connect() {
                    Ok(s) => return Ok(s),
                    Err(e) if !ipc::server_is_absent(&e) => {
                        return Err(ipc::connection_error(&ipc::base_name(), &e).into());
                    }
                    Err(_) => {}
                }
                if t.elapsed() > Duration::from_secs(5) {
                    return Err(crate::api::ApiError::new(
                        "server_not_running",
                        tr(lang, "cli.err.start_failed"),
                    )
                    .into());
                }
            }
        }
    }
}

/// Connect to an explicit IPC relay without starting or falling back to Local.
pub fn connect_to(base: Option<&str>, start: bool, lang: Lang) -> Result<Stream> {
    match base {
        None => connect(start, lang),
        Some(base) => ipc::connect_named(base).map_err(|e| ipc::connection_error(base, &e).into()),
    }
}

/// One-shot command (ls, kill...). Prints the server's reply.
pub fn simple(cmd: Command) -> Result<()> {
    let lang = lang();
    let s = connect(false, lang)?;
    let (mut r, mut w) = s.split();
    write_msg(&mut w, &ClientMsg::Hello(cmd))?;
    // Every hub, old or new, answers with whole frames and then closes, so no end marker is
    // needed: the reply is complete if it has a frame and ends between frames.
    let mut answered = false;
    loop {
        match next_reply(&mut r) {
            Ok(Some(ServerMsg::Text(t))) => print!("{t}"),
            Ok(Some(ServerMsg::Error(e))) => return Err(anyhow!(e)),
            Ok(Some(_)) => {}
            Ok(None) if answered => return Ok(()),
            Ok(None) => return Err(anyhow!(tr(lang, "cli.err.no_reply"))),
            Err(err) => {
                return Err(anyhow!(trf(
                    lang,
                    "cli.err.reply_cut_off",
                    &[("err", &err)]
                )));
            }
        }
        answered = true;
    }
}

/// The next reply frame, or `None` when the hub closed the connection between frames. An end of
/// stream inside a frame is an error.
fn next_reply(r: &mut dyn Read) -> io::Result<Option<ServerMsg>> {
    let mut first = [0; 1];
    loop {
        match r.read(&mut first) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
    }
    read_msg(&mut (&first[..]).chain(r)).map(Some)
}

/// `new -d`: create a session in the background and return.
pub fn new_detached(session: Option<String>) -> Result<()> {
    let s = connect(true, lang())?;
    let (mut r, mut w) = s.split();
    let (cols, rows) = terminal::size().unwrap_or((120, 30));
    let cwd = std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    write_msg(
        &mut w,
        &ClientMsg::Hello(Command::Attach {
            session,
            create: true,
            cols,
            rows,
            cwd,
            detached: true,
            env: crate::theme::ClientEnv::detect(),
        }),
    )?;
    match read_msg::<ServerMsg>(&mut r)? {
        ServerMsg::Error(e) => Err(anyhow!(e)),
        ServerMsg::Text(t) => {
            print!("{t}");
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn attach(session: Option<String>, create: bool) -> Result<()> {
    attach_target(session, None, None, create)
}

fn workspace_id(workspace: &str) -> Result<usize> {
    workspace
        .strip_prefix('w')
        .and_then(|digits| digits.parse::<usize>().ok())
        .filter(|id| *id > 0 && format!("w{id}") == workspace)
        .ok_or_else(|| {
            crate::cli_error::usage(
                "workspace ID must be w followed by a positive integer, e.g. crewdesk-hub attach-workspace w1",
            )
        })
}

pub fn attach_workspace(workspace: &str) -> Result<()> {
    attach_target(None, Some(workspace_id(workspace)?), None, false)
}

/// Carry both the stable ID and observed daemon lifetime into the attach lock.
pub fn attach_workspace_epoch(workspace: &str, epoch: &str) -> Result<()> {
    if epoch.is_empty() || epoch.len() > 128 || epoch.chars().any(char::is_control) {
        return Err(anyhow!("invalid expected server epoch"));
    }
    attach_target(None, Some(workspace_id(workspace)?), Some(epoch), false)
}

const NON_INTERACTIVE: &str = "attach needs an interactive terminal; from scripts use: crewdesk-hub new -d -s NAME | crewdesk-hub session list | crewdesk-hub pane list";

/// Attaching takes over the terminal, so a piped caller (script, agent, CI) is refused with a
/// usage error instead of spawning a daemon, creating a session or hanging in raw mode.
fn interactive_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// Why a non-interactive attach without create fails, found with a read-only snapshot so the
/// probe never registers a client, resizes the session or bumps its last-used time. The
/// server's own errors keep precedence: no server, then a missing session or workspace (same
/// text the attach handshake replies with), and only then the terminal usage error.
fn refuse_non_interactive_attach(
    session: Option<&str>,
    workspace_id: Option<usize>,
    lang: Lang,
) -> anyhow::Error {
    let snapshot = match connect(false, lang) {
        Ok(stream) => request_over(stream, crate::api::Request::ApiSnapshot),
        Err(error) => return error,
    };
    let value = match snapshot {
        Ok(crate::api::Reply::Json(value)) => value,
        Ok(_) => return anyhow!("unexpected snapshot reply from server"),
        Err(error) => return error.into(),
    };
    let sessions = value["sessions"].as_array().cloned().unwrap_or_default();
    let field = |key: &str, wanted: &str| sessions.iter().any(|s| s[key] == wanted);
    match (workspace_id, session) {
        (Some(id), _) if !field("workspace_id", &crate::workspace::workspace_id_str(id)) => {
            anyhow!("can't find workspace: w{id}")
        }
        (None, Some(name)) if !field("name", name) => anyhow!("can't find session: {name}"),
        (None, None) if sessions.is_empty() => anyhow!("no sessions"),
        _ => crate::cli_error::usage(NON_INTERACTIVE),
    }
}

fn nested_session() -> Result<bool> {
    if crate::brand::env_os("").is_none() {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        // A restarted server cannot clear markers inherited by an outside shell. Only
        // reject a process that actually descends from the server (or a legacy pane).
        let root = match crate::brand::env_var("SERVER_PID")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|pid| *pid > 0)
        {
            Some(pid) => Some(pid),
            None => {
                let pane = crate::brand::env_var("PANE_ID")
                    .ok()
                    .and_then(|value| crate::api::parse_pane_id(&value))
                    .or_else(|| {
                        crate::brand::env_var("")
                            .ok()
                            .and_then(|value| value.parse::<usize>().ok())
                            .filter(|id| *id > 0)
                    });
                let Some(pane) = pane else {
                    return Ok(true);
                };
                match request(crate::api::Request::PaneGet { pane }) {
                    Ok(crate::api::Reply::Json(value)) => {
                        #[derive(serde::Deserialize)]
                        struct PaneReply {
                            pane: PaneProcess,
                        }
                        #[derive(serde::Deserialize)]
                        struct PaneProcess {
                            root_process_id: Option<u32>,
                        }
                        serde_json::from_value::<PaneReply>(value)?
                            .pane
                            .root_process_id
                    }
                    Ok(_) => return Err(anyhow!("unexpected pane reply from server")),
                    Err(error)
                        if matches!(
                            error.code.as_str(),
                            "pane_not_found" | "server_not_running"
                        ) =>
                    {
                        return Ok(false);
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        };
        // Older daemons lack the process field; retain their guard. A failed process
        // snapshot also keeps the guard instead of silently permitting real nesting.
        Ok(root.is_none_or(|root| {
            crate::agent_detection::process_descends_from(root, std::process::id()).unwrap_or(true)
        }))
    }
    #[cfg(not(windows))]
    Ok(true)
}

fn attach_target(
    session: Option<String>,
    workspace_id: Option<usize>,
    expected_epoch: Option<&str>,
    create: bool,
) -> Result<()> {
    let lang = lang();
    if nested_session()? {
        return Err(anyhow!(tr(lang, "cli.err.nested")));
    }
    // The epoch handoff is driven by federation tooling; keep its behaviour unchanged.
    if expected_epoch.is_none() && !interactive_terminal() {
        if create {
            // Before connect: a create may spawn the daemon and always makes a session.
            return Err(crate::cli_error::usage(NON_INTERACTIVE));
        }
        // Never send the attach handshake: it would resize a live session for nothing.
        return Err(refuse_non_interactive_attach(
            session.as_deref(),
            workspace_id,
            lang,
        ));
    }
    let s = connect(create, lang)?;
    let (mut r, mut w) = s.split();
    let (cols, rows) = terminal::size().unwrap_or((80, 24));
    let cwd = std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let command = match (workspace_id, expected_epoch) {
        (Some(workspace_id), Some(epoch)) => Command::AttachWorkspaceEpoch {
            workspace_id,
            epoch: epoch.to_owned(),
            cols,
            rows,
            env: crate::theme::ClientEnv::detect(),
        },
        (Some(workspace_id), None) => Command::AttachWorkspace {
            workspace_id,
            cols,
            rows,
            env: crate::theme::ClientEnv::detect(),
        },
        (None, None) => Command::Attach {
            session,
            create,
            cols,
            rows,
            cwd,
            detached: false,
            env: crate::theme::ClientEnv::detect(),
        },
        (None, Some(_)) => return Err(anyhow!("epoch attachment requires a workspace ID")),
    };
    write_msg(&mut w, &ClientMsg::Hello(command))?;

    // Wait for the first message so errors print on a normal terminal.
    let first: ServerMsg = read_msg(&mut r).map_err(|error| {
        if expected_epoch.is_some() {
            anyhow!(
                "epoch attachment was not accepted; use matching Crew versions and refresh federation: {error}"
            )
        } else {
            anyhow!(error)
        }
    })?;
    if let ServerMsg::Error(e) = first {
        return Err(anyhow!(e));
    }

    let mut out = std::io::stdout();
    terminal::enable_raw_mode()?;
    let guard = TerminalGuard;
    execute!(
        out,
        terminal::EnterAlternateScreen,
        event::EnableMouseCapture,
        event::EnableBracketedPaste,
        terminal::Clear(terminal::ClearType::All)
    )?;

    let (tx, rx) = mpsc::channel::<String>();
    let first_out = match first {
        ServerMsg::Output(s) => Some(s),
        _ => None,
    };
    std::thread::spawn(move || {
        let mut out = std::io::stdout();
        if let Some(s) = first_out {
            let _ = out.write_all(s.as_bytes());
            let _ = out.flush();
        }
        loop {
            match read_msg::<ServerMsg>(&mut r) {
                Ok(ServerMsg::Output(s)) => {
                    let _ = out.write_all(s.as_bytes());
                    let _ = out.flush();
                }
                Ok(ServerMsg::Exit(reason)) => {
                    let _ = tx.send(reason);
                    return;
                }
                Ok(ServerMsg::Error(e)) => {
                    let _ = tx.send(format!("error: {e}"));
                    return;
                }
                Ok(ServerMsg::Text(_) | ServerMsg::Api(_)) => {}
                Ok(ServerMsg::Grid(_)) => {
                    let _ =
                        tx.send("unexpected native-grid message on a terminal attachment".into());
                    return;
                }
                Err(_) => {
                    let _ = tx.send("server exited".into());
                    return;
                }
            }
        }
    });

    let reason = loop {
        if let Ok(r) = rx.try_recv() {
            break r;
        }
        if event::poll(Duration::from_millis(50))? {
            let mut ev = event::read()?;
            if let Some(image_only) = crate::clipboard::image_shortcut(&ev) {
                let failure = match crate::clipboard::read_image() {
                    Ok(Some(path)) => {
                        // Forward slashes also work in Windows agent image-path parsers.
                        let path = path.to_string_lossy().replace('\\', "/");
                        ev = event::Event::Paste(format!("\"{path}\" "));
                        None
                    }
                    Ok(None) if image_only => Some(tr(lang, "cli.clipboard.no_image").to_owned()),
                    Ok(None) => None,
                    Err(error) => Some(trf(
                        lang,
                        "cli.clipboard.failed",
                        &[("error", &format!("{error:#}"))],
                    )),
                };
                if let Some(message) = failure {
                    // Reuse a known wire envelope: older daemons ignore this attached
                    // command instead of disconnecting on an unknown message variant.
                    let notice = ClientMsg::Hello(Command::Run {
                        line: format!("display-message {}", crate::commands::quote(&message)),
                    });
                    if write_msg(&mut w, &notice).is_err() {
                        break "connection lost".into();
                    }
                    // A clipboard access error must not swallow an ordinary Ctrl+V.
                    if image_only {
                        continue;
                    }
                }
            }
            if write_msg(&mut w, &ClientMsg::Event(ev)).is_err() {
                break "connection lost".into();
            }
        }
    };

    drop(guard);
    println!("[{}]", exit_text(lang, &reason));
    Ok(())
}

/// Restores the terminal (raw mode, alternate screen, mouse/paste modes) on drop, so an
/// error return or panic after `enable_raw_mode` cannot leave the terminal broken.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = execute!(
            std::io::stdout(),
            event::DisableBracketedPaste,
            event::DisableMouseCapture,
            crossterm::cursor::Show,
            terminal::LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

/// herdr-style API command: prints `{"result": ...}` JSON (or raw text) on stdout and
/// returns 0; on failure prints `{"error": {code, message}}` on stderr and returns 1.
pub fn request(req: crate::api::Request) -> crate::api::ApiResult {
    let start = match &req {
        crate::api::Request::Workspace(r) => crate::workspace::starts_server(r),
        crate::api::Request::Worktree(_) => true,
        _ => false,
    };
    let s = connect(start, Lang::En).map_err(api_connect_error)?;
    // An events read with --kind/--pane must come back filtered (see events::check_filter_applied).
    let filtered = crate::events::requests_filter(&req);
    let check = req.clone();
    let result = crate::events::check_filter_applied(filtered, request_over(s, req));
    // An older hub drops an unknown `account` field and opens the default login instead.
    if let Ok(crate::api::Reply::Json(value)) = &result {
        crate::account::verify_created(&check, value)?;
    }
    result
}

/// Send one API request over an already connected stream and read its reply.
fn request_over(s: Stream, req: crate::api::Request) -> crate::api::ApiResult {
    use crate::api::ApiError;
    let (mut r, mut w) = s.split();
    write_msg(&mut w, &ClientMsg::Hello(Command::Api(req)))
        .map_err(|e| ApiError::new("transport_error", e.to_string()))?;
    match read_msg::<ServerMsg>(&mut r)
        .map_err(|e| ApiError::new("transport_error", e.to_string()))?
    {
        ServerMsg::Api(result) => result,
        ServerMsg::Error(e) => Err(ApiError::new("server_error", e)),
        _ => Err(ApiError::new(
            "transport_error",
            "unexpected reply from server",
        )),
    }
}

pub(crate) fn api_connect_error(error: anyhow::Error) -> crate::api::ApiError {
    error
        .downcast::<crate::api::ApiError>()
        .unwrap_or_else(|error| crate::api::ApiError::new("transport_error", error.to_string()))
}

pub fn api(req: crate::api::Request) -> Result<i32> {
    use crate::api::Reply;
    match request(req) {
        Ok(Reply::Json(v)) => {
            println!("{}", serde_json::json!({ "result": v }));
            Ok(0)
        }
        Ok(Reply::Text(t)) => {
            print!("{t}");
            if !t.is_empty() && !t.ends_with('\n') {
                println!();
            }
            Ok(0)
        }
        Err(e) => {
            eprintln!("{}", serde_json::json!({ "error": e }));
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_reasons_are_translated_for_zh_tw_and_kept_in_english() {
        let cases = [
            ("detached (from session work)", "已離開（工作階段 work）"),
            ("exited", "已結束"),
            ("connection lost", "連線中斷"),
            ("server exited", "伺服器已結束"),
            ("error: boom", "錯誤：boom"),
            ("unexpected reason", "unexpected reason"),
        ];
        for (reason, zh) in cases {
            assert_eq!(exit_text(Lang::En, reason), reason, "english {reason}");
            assert_eq!(exit_text(Lang::ZhTw, reason), zh, "zh-TW {reason}");
        }
    }

    #[test]
    fn client_language_follows_override_then_detection() {
        assert_eq!(lang_for(None, Some(Lang::ZhTw)), Lang::ZhTw);
        assert_eq!(lang_for(Some(""), Some(Lang::ZhTw)), Lang::ZhTw);
        assert_eq!(lang_for(Some("en"), Some(Lang::ZhTw)), Lang::En);
        assert_eq!(lang_for(Some("zh-TW"), None), Lang::ZhTw);
        assert_eq!(lang_for(None, None), Lang::En);
    }
}
