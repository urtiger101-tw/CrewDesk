//! Runtime objects owned by the multiplexer server.
use crate::api::Status;
use crate::config::Config;
use crate::copy::CopyState;
use crate::layout::{Node, Rect};
use crate::render::Frame;
use portable_pty::{Child, MasterPty};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Explicit launch overrides and transient resolved profile defaults.
#[derive(Default)]
pub(crate) struct Launch {
    pub env: BTreeMap<String, String>,
    pub shell: Option<Vec<String>>,
    pub profile: Option<String>,
    /// Runtime defaults only; never copied into Session.env or persisted Pane.env.
    pub profile_env: Option<BTreeMap<String, String>>,
    /// Registered account name; its environment is derived at spawn and never stored.
    pub account: Option<String>,
}

/// Phase of an OSC 133 shell-integration mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellPhase {
    Prompt,
    Input,
    Running,
    Finished,
}

/// Latest OSC 133 shell-integration mark observed on a pane.
/// Advisory only: ConPTY may swallow OSC 133 and shells require integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ShellMark {
    pub phase: ShellPhase,
    pub exit_code: Option<i32>,
}

/// Cap pending `pane.command_finished` events buffered between reader drains.
const OSC133_MAX_PENDING: usize = 32;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ProgramStatus {
    pub state: Status,
    pub agent: Option<String>,
}

const PROGRAM_PREFIX: &[u8] = b"\x1b]7501;";
const PROGRAM_PAYLOAD_LIMIT: usize = 4096 - PROGRAM_PREFIX.len() - 2;

fn program_label(value: &str) -> Option<String> {
    let label: String = value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .flat_map(char::to_lowercase)
        .collect();
    let name = label.trim();
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    // Follow the process detector's executable kinds. An unknown app is a label
    // in its own right, even if its name happens to end in ".exe".
    let name = match stem {
        "cursor-agent" => "cursor",
        "kiro-cli" => "kiro",
        "claude" | "codex" | "sigma" | "opencode" | "gemini" | "agy" | "grok" | "copilot"
        | "pi" | "omp" | "mastracode" | "droid" | "hermes" | "kilo" | "kimi" | "amp" | "qwen"
        | "letta" | "maki" | "muse" | "aider" => stem,
        _ => name,
    };
    (!name.is_empty()).then(|| name.to_owned())
}

pub(super) enum PaneOutput<'a> {
    Terminal(&'a [u8]),
    ProgramStart,
    Report(Option<ProgramStatus>),
    Query(&'static [u8]),
}

fn program_message(payload: &[u8], terminator: &'static [u8]) -> Option<PaneOutput<'static>> {
    if payload == b"?" {
        return Some(PaneOutput::Query(terminator));
    }
    let mut state = None;
    let mut app = None;
    for pair in std::str::from_utf8(payload).ok()?.split(':') {
        if let Some((key, value)) = pair.split_once('=') {
            let value = value.trim();
            match key.trim() {
                key if key.len() > 16 => return None,
                "id" if !value.is_empty() => return None,
                "app" if value.len() > 32 => return None,
                "app" => app = Some(value),
                "state" => state = Some(value),
                _ => {}
            }
        }
    }
    let state = match state? {
        "working" => Status::Working,
        "blocked" => Status::Blocked,
        "done" | "error" | "idle" => Status::Idle,
        "clear" => return Some(PaneOutput::Report(None)),
        _ => return None,
    };
    Some(PaneOutput::Report(Some(ProgramStatus {
        state,
        agent: app.and_then(program_label),
    })))
}

#[derive(Default)]
enum OscFrame {
    #[default]
    Text,
    Prefix(usize),
    Payload,
    Invalid,
    Terminator(bool),
    // Forward other control strings verbatim, including embedded escape sequences.
    Other {
        osc: bool,
        escape: bool,
    },
}

impl OscFrame {
    fn after_escape(byte: u8, terminal: &mut Vec<u8>) -> Self {
        match byte {
            b']' => Self::Prefix(2),
            0x1b => {
                terminal.push(0x1b);
                Self::Prefix(1)
            }
            _ => {
                terminal.extend_from_slice(&[0x1b, byte]);
                if matches!(byte, b'P' | b'X' | b'^' | b'_') {
                    Self::Other {
                        osc: false,
                        escape: false,
                    }
                } else {
                    Self::Text
                }
            }
        }
    }
}

/// vt100 discards the OSC terminator and some control bytes before its callback.
/// Frame 7501 at the PTY boundary so validation sees the original bytes (including
/// every semicolon), and an unterminated report cannot grow the VT parser's buffer.
#[derive(Default)]
pub(super) struct ProgramOsc {
    frame: OscFrame,
    payload: Vec<u8>,
    /// A terminal query cut off at the end of the last read of this stream.
    pub(super) query_tail: crate::keys::QueryTail,
}

impl ProgramOsc {
    pub fn process(&mut self, bytes: &[u8], mut emit: impl FnMut(PaneOutput<'_>)) {
        // Ordinary text and CSI traffic can go straight to vt100 in one borrowed slice.
        if matches!(self.frame, OscFrame::Text)
            && !bytes
                .split(|&b| b == 0x1b)
                .skip(1)
                .any(|tail| matches!(tail.first(), None | Some(b']' | b'P' | b'X' | b'^' | b'_')))
        {
            emit(PaneOutput::Terminal(bytes));
            return;
        }
        let mut terminal = Vec::new();
        for &byte in bytes {
            self.frame = match self.frame {
                OscFrame::Text if byte == 0x1b => OscFrame::Prefix(1),
                OscFrame::Text => {
                    terminal.push(byte);
                    OscFrame::Text
                }
                OscFrame::Prefix(1) => OscFrame::after_escape(byte, &mut terminal),
                OscFrame::Prefix(n) if byte == PROGRAM_PREFIX[n] => {
                    if n + 1 == PROGRAM_PREFIX.len() {
                        if !terminal.is_empty() {
                            emit(PaneOutput::Terminal(&terminal));
                            terminal.clear();
                        }
                        self.payload.clear();
                        emit(PaneOutput::ProgramStart);
                        OscFrame::Payload
                    } else {
                        OscFrame::Prefix(n + 1)
                    }
                }
                OscFrame::Prefix(n) => {
                    terminal.extend_from_slice(&PROGRAM_PREFIX[..n]);
                    terminal.push(byte);
                    if matches!(byte, 7 | 0x18 | 0x1a) {
                        OscFrame::Text
                    } else {
                        OscFrame::Other {
                            osc: true,
                            escape: byte == 0x1b,
                        }
                    }
                }
                OscFrame::Other { osc, escape } => {
                    terminal.push(byte);
                    if (escape && byte == b'\\')
                        || (osc && byte == 7)
                        || matches!(byte, 0x18 | 0x1a)
                    {
                        OscFrame::Text
                    } else {
                        OscFrame::Other {
                            osc,
                            escape: byte == 0x1b,
                        }
                    }
                }
                OscFrame::Payload | OscFrame::Invalid => {
                    let valid = matches!(self.frame, OscFrame::Payload);
                    match byte {
                        7 => {
                            if valid && let Some(message) = program_message(&self.payload, b"\x07")
                            {
                                emit(message);
                            }
                            OscFrame::Text
                        }
                        0x1b => OscFrame::Terminator(valid),
                        0x18 | 0x1a => OscFrame::Text,
                        _ if !valid
                            || byte.is_ascii_control()
                            || self.payload.len() == PROGRAM_PAYLOAD_LIMIT =>
                        {
                            OscFrame::Invalid
                        }
                        _ => {
                            self.payload.push(byte);
                            OscFrame::Payload
                        }
                    }
                }
                OscFrame::Terminator(valid) if byte == b'\\' => {
                    if valid && let Some(message) = program_message(&self.payload, b"\x1b\\") {
                        emit(message);
                    }
                    OscFrame::Text
                }
                // An ESC followed by anything except '\' aborts the report and
                // starts a new VT sequence. Preserve the output following it.
                OscFrame::Terminator(_) => OscFrame::after_escape(byte, &mut terminal),
            };
        }
        if !terminal.is_empty() {
            emit(PaneOutput::Terminal(&terminal));
        }
    }
}

/// Terminal titles are untrusted display hints, not agent identity or lifecycle reports.
#[derive(Default)]
pub struct PaneCallbacks {
    pub(super) program_status: Option<ProgramStatus>,
    pub terminal_title: Option<String>,
    /// Latest OSC 52 clipboard write from the app, waiting for the server to deliver it.
    pub clipboard: Option<String>,
    /// Latest OSC 133 shell-integration mark observed on this pane.
    pub shell: Option<ShellMark>,
    /// Completed commands (`133;D[;code]`) waiting to be drained into `pane.command_finished`.
    pub command_finished: Vec<Option<i32>>,
}

fn parse_osc133_exit_code(raw: &[u8]) -> Option<i32> {
    let s = std::str::from_utf8(raw).ok()?;
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<i32>().ok()
}

impl PaneCallbacks {
    fn handle_osc133(&mut self, rest: &[&[u8]]) {
        let Some((kind, extra)) = rest.split_first() else {
            return;
        };
        let mark = match *kind {
            b"A" => ShellMark {
                phase: ShellPhase::Prompt,
                exit_code: None,
            },
            b"B" => ShellMark {
                phase: ShellPhase::Input,
                exit_code: None,
            },
            b"C" => ShellMark {
                phase: ShellPhase::Running,
                exit_code: None,
            },
            b"D" => {
                let exit_code = match extra.first().copied() {
                    None | Some(b"") => None,
                    Some(raw) => match parse_osc133_exit_code(raw) {
                        Some(code) => Some(code),
                        None => return,
                    },
                };
                ShellMark {
                    phase: ShellPhase::Finished,
                    exit_code,
                }
            }
            _ => return,
        };
        self.shell = Some(mark);
        if mark.phase == ShellPhase::Finished {
            if self.command_finished.len() >= OSC133_MAX_PENDING {
                self.command_finished.remove(0);
            }
            self.command_finished.push(mark.exit_code);
        }
    }
}

/// Largest OSC 52 payload accepted from an app (base64 bytes), about 768 KiB of text.
/// Kept small because it is also forwarded to attached terminal clients.
pub const OSC52_MAX_ENCODED: usize = 1 << 20;

impl vt100::Callbacks for PaneCallbacks {
    /// OSC 52 write, as Windows Terminal and xterm allow. Reads (`?`) are never answered.
    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, _ty: &[u8], data: &[u8]) {
        if data.len() > OSC52_MAX_ENCODED {
            return;
        }
        if let Some(bytes) = crate::copy::base64_decode(data) {
            self.clipboard = Some(String::from_utf8_lossy(&bytes).into_owned());
        }
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        let title: String = String::from_utf8_lossy(title)
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            .take(80)
            .collect();
        let title = title.trim();
        self.terminal_title = (!title.is_empty()).then(|| title.to_owned());
    }

    fn unhandled_osc(&mut self, screen: &mut vt100::Screen, params: &[&[u8]]) {
        // vt100 splits OSC text on semicolons and only dispatches two-part titles itself.
        match params {
            [b"0" | b"2", title @ ..] => {
                self.set_window_title(screen, &title.join(&b';'));
            }
            [b"133", rest @ ..] => {
                self.handle_osc133(rest);
            }
            _ => {}
        }
    }
}

pub type PaneParser = vt100::Parser<PaneCallbacks>;

pub struct Pane {
    pub parser: PaneParser,
    pub master: Box<dyn MasterPty + Send>,
    pub writer: super::input_writer::QueuedWriter,
    pub child: Box<dyn Child + Send + Sync>,
    pub(crate) root_identity: Option<crate::process_tree::Identity>,
    pub rect: Rect,
    pub last_output: Instant,
    /// Start of an explicitly reported completion; visual decay does not change API status.
    pub done_since: Option<Instant>,
    pub attention: bool,
    pub auto_focus_disabled: bool,
    /// when the pane was spawned; startup output does not count as unseen work
    pub started: Instant,
    pub copy: Option<CopyState>,
    /// reported agent state (herdr-style `pane report-agent`)
    pub agent: Option<crate::api::AgentInfo>,
    /// Counts of the agent's work reports, for waits that poll.
    pub(crate) turns: crate::api::agent::Turns,
    /// Until when unfinished subagents keep a finished agent in `working`.
    pub(crate) subagent_hold: Option<Instant>,
    /// State of CrewDesk's injected Claude hooks; it writes `agent`.
    pub(crate) claude_hooks: crate::integrations::claude_status::Tracker,
    /// A saved agent command was submitted in this daemon lifetime; repeated resume
    /// actions must not submit it again while waiting for a live agent report.
    pub resume_requested: bool,
    /// A bare shell recreated from a saved layout, not yet used for new input.
    pub restored_shell: bool,
    /// Inferred process identity; never substitutes for a reported lifecycle authority.
    pub detected_agent: Option<crate::agent_detection::Detection>,
    /// Tier-3 prompt heuristic match, valid only while `last_output == output_mark`.
    pub prompt_hint: Option<crate::attention::PromptHint>,
    /// user label (`pane rename`)
    pub label: Option<String>,
    /// working directory the pane was started in
    pub cwd: Option<String>,
    /// Explicit environment overrides, inherited by splits and persisted with the pane.
    pub env: BTreeMap<String, String>,
    /// Profile name only; env keeps explicit overrides for profile panes.
    pub profile: Option<String>,
    /// Account name only. Its tool homes are derived at spawn, never kept in `env`.
    pub account: Option<String>,
    /// Validated plugin directories actually prepended when this pane was started.
    pub plugin_path_dirs: Vec<String>,
    /// Problems encountered while resolving this pane's plugin directories.
    pub plugin_path_diagnostics: Vec<String>,
    /// Set when the pane's console host ended while processes under it still run.
    pub host_lost: Option<crate::server::host::HostLost>,
    /// Set when the pane's root process exited while its console host still serves processes
    /// under it: their last seen (pid, executable). The pane stays live, without a banner.
    pub(crate) root_exited: Option<Vec<crate::agent_detection::Survivor>>,
}

impl Pane {
    pub(crate) fn program_status(&self) -> Option<&ProgramStatus> {
        if self.root_exited.is_some() || self.host_lost.is_some() {
            return None;
        }
        self.parser.callbacks().program_status.as_ref()
    }

    /// Display kind and its source. Only `agent` carries an instance or sequence.
    pub(crate) fn effective_agent_kind(&self) -> Option<(&str, &'static str)> {
        if let Some(agent) = &self.agent {
            Some((&agent.agent, "explicit-report"))
        } else if let Some(label) = self.program_status().and_then(|s| s.agent.as_deref()) {
            Some((label, "program-status"))
        } else {
            self.detected_agent
                .as_ref()
                .map(|d| (d.agent.as_str(), "process-detection"))
        }
    }

    /// Run a vt100 operation on this pane, containing its panics (see [`contain_vt`]).
    pub fn vt<R>(&mut self, scrollback: usize, f: impl FnOnce(&mut PaneParser) -> R) -> Option<R> {
        let (rows, cols) = (self.rect.h, self.rect.w);
        // A screen reset must not discard the root program's last report.
        let program = self.parser.callbacks_mut().program_status.take();
        let r = contain_vt(&mut self.parser, rows, cols, scrollback, f);
        self.parser.callbacks_mut().program_status = program;
        if r.is_none() {
            self.copy = None;
        }
        r
    }

    pub fn busy(&self, cfg: &Config) -> bool {
        self.last_output.elapsed().as_secs_f32() < cfg.busy_secs
    }

    /// Valid tier-3 prompt heuristic rule for this pane, or `None` when disabled,
    /// superseded by an explicit report, missing a detected agent, or invalidated by newer output.
    pub fn active_prompt_hint(&self, cfg: &Config) -> Option<&'static str> {
        if !cfg.attention_heuristic
            || self.agent.is_some()
            || self.program_status().is_some()
            || self.detected_agent.is_none()
        {
            return None;
        }
        self.prompt_hint
            .filter(|h| h.output_mark == self.last_output)
            .map(|h| h.rule)
    }

    /// Name of the foreground process in this pane, if the platform lets us find it.
    pub fn foreground_name(&self) -> Option<String> {
        #[cfg(unix)]
        {
            let pid = self.master.process_group_leader()?;
            #[cfg(target_os = "linux")]
            {
                return std::fs::read_to_string(format!("/proc/{pid}/comm"))
                    .ok()
                    .map(|s| s.trim().to_string());
            }
            #[cfg(target_os = "macos")]
            {
                let mut buf = [0u8; 256];
                let n = unsafe {
                    libc::proc_name(pid, buf.as_mut_ptr() as *mut libc::c_void, buf.len() as u32)
                };
                if n > 0 {
                    return Some(String::from_utf8_lossy(&buf[..n as usize]).into_owned());
                }
                return None;
            }
            #[allow(unreachable_code)]
            {
                let _ = pid;
                None
            }
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

/// vt100 0.16.2 can panic on wide characters at the last column after a resize. Without
/// containment the panic would poison the server lock and every later request would fail.
/// On panic the terminal state is reset to an empty `rows`x`cols` screen; the shell keeps running.
pub fn contain_vt<CB: vt100::Callbacks + Default, R>(
    parser: &mut vt100::Parser<CB>,
    rows: u16,
    cols: u16,
    scrollback: usize,
    f: impl FnOnce(&mut vt100::Parser<CB>) -> R,
) -> Option<R> {
    // Survivable, but it costs the pane its history: keep a record to find the cause.
    match crate::crash::catch_handled(std::panic::AssertUnwindSafe(|| f(parser))) {
        Ok(r) => Some(r),
        Err(_) => {
            crate::log!("vt100 panic contained; terminal reset to {cols}x{rows}");
            *parser = vt100::Parser::new_with_callbacks(
                rows.max(2),
                cols.max(2),
                scrollback,
                CB::default(),
            );
            None
        }
    }
}

pub struct Window {
    /// Stable tab identifier, independent of its display name and vector index.
    pub id: usize,
    pub name: String,
    pub manual_name: bool,
    pub layout: Node,
    pub active: usize,
    pub zoomed: bool,
    /// Last explicitly selected preset; retained for deterministic next-layout.
    pub layout_preset: Option<crate::layout::Preset>,
}

impl Window {
    pub fn panes(&self) -> Vec<usize> {
        let mut v = vec![];
        self.layout.leaves(&mut v);
        v
    }
}

pub struct Session {
    /// Stable workspace identifier, preserved when renamed and restored.
    pub id: usize,
    pub name: String,
    pub windows: Vec<Window>,
    pub active: usize,
    pub cols: u16,
    pub rows: u16,
    pub sidebar: bool,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub last_used: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PromptKind {
    Command,
    RenameWindow,
    RenameSession,
    /// y/n question; `Prompt::pending` runs on `y`, anything else cancels
    Confirm,
}

pub struct Prompt {
    pub kind: PromptKind,
    /// input text; for `Confirm` the question shown (without the " (y/n) " suffix)
    pub buf: String,
    /// cursor position in `buf`, in chars (0..=buf.chars().count())
    pub cur: usize,
    /// command line run when a `Confirm` prompt is answered `y`
    pub pending: Option<String>,
    /// `:` history position while browsing with Up/Down (index into `State.history`)
    pub hist: Option<usize>,
    /// for `Confirm`: the pane that was active when asked; `y` refuses if it changed
    pub expect_pane: Option<usize>,
}

impl Prompt {
    /// Text prompt with the cursor at the end.
    pub fn new(kind: PromptKind, buf: String) -> Prompt {
        let cur = buf.chars().count();
        Prompt {
            kind,
            buf,
            cur,
            pending: None,
            hist: None,
            expect_pane: None,
        }
    }

    /// y/n prompt that runs `command` on `y`.
    pub fn confirm(question: String, command: String) -> Prompt {
        Prompt {
            kind: PromptKind::Confirm,
            buf: question,
            cur: 0,
            pending: Some(command),
            hist: None,
            expect_pane: None,
        }
    }
}

/// Transient status-bar message.
pub struct Message {
    pub text: String,
    pub at: Instant,
    /// errors render with the error token and stay longer
    pub error: bool,
    /// a success (copied, config reloaded): shown with the ok glyph; language independent
    pub ok: bool,
}

impl Message {
    pub fn ttl(&self) -> Duration {
        Duration::from_secs(if self.error { 5 } else { 3 })
    }
}

/// A left-button gesture, committed only on release for pane and tab moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Copy {
        pane: usize,
        row: i64,
        col: u16,
        moved: bool,
    },
    Pane {
        workspace: usize,
        tab: usize,
        pane: usize,
        start: (u16, u16),
        size: (u16, u16),
        moved: bool,
    },
    Tab {
        workspace: usize,
        tab: usize,
        start: (u16, u16),
        size: (u16, u16),
        moved: bool,
    },
}

pub struct Client {
    pub focus: super::autofocus::ClientFocus,
    pub session: String,
    pub(crate) sender: Box<dyn super::client_outbox::ClientSender>,
    pub prefix: bool,
    pub frame: Frame,
    pub prompt: Option<Prompt>,
    pub chooser: Option<usize>,
    pub popup: Option<(Vec<String>, usize)>,
    pub message: Option<Message>,
    /// In-progress mouse gesture.
    pub drag: Option<Drag>,
    /// terminal capabilities reported at attach (theme resolution)
    pub env: crate::theme::ClientEnv,
}
