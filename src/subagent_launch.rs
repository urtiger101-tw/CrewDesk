//! CrewDesk-owned subagent launch: for CLIs without a usable lifecycle hook. The operator
//! names an exact argv, CrewDesk runs it directly (no shell) with stdin closed, streams its
//! output to the child's view, and reports completion from the real process exit. It needs
//! no controller and no model. Child output is display data only.
use crate::subagent::{
    ChildKey, ChildState, Event, MAX_CHUNK_BYTES, Outcome, Request, is_identifier,
};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(30);
const FLUSH_EVERY: Duration = Duration::from_millis(100);
/// How long to collect output after the owned child exits. A descendant that inherited the
/// pipes must not keep the view open after the child itself has ended.
const DRAIN_GRACE: Duration = Duration::from_millis(500);
const CHUNK_QUEUE: usize = 64;
const READ_BYTES: usize = 4096;
const FINAL_ATTEMPTS: usize = 3;
const FINAL_RETRY: Duration = Duration::from_millis(200);
/// How often a quiet child checks that its parent pane still exists.
const HEARTBEAT: Duration = Duration::from_secs(2);
/// A `Sink` error meaning the parent pane has closed.
pub const PARENT_GONE: &str = "parent pane is gone";

/// Where lifecycle events go. A trait so tests can observe them without a daemon.
pub trait Sink: Sync {
    fn send(&self, request: Request) -> Result<(), String>;
}

/// Delivers events to the local daemon over the authenticated CLI route.
pub struct IpcSink;

impl Sink for IpcSink {
    fn send(&self, request: Request) -> Result<(), String> {
        crate::integrations::query(crate::api::Request::Subagent(request))
            .map(|_| ())
            .map_err(|error| {
                if error.code == "pane_not_found" {
                    PARENT_GONE.to_owned()
                } else {
                    error.message
                }
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub key: ChildKey,
    pub agent: Option<String>,
    pub label: Option<String>,
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Success,
    Failed(Option<i32>),
    Cancelled,
    /// The program never started; the view was opened and closed with the reason.
    NotStarted(String),
    /// Waiting on the child failed, so its outcome is unknown and the view stays open.
    Unknown(String),
}

impl Exit {
    /// The status a CLI launch exits with.
    pub fn code(&self) -> i32 {
        match self {
            Self::Success => 0,
            Self::Failed(code) => code.filter(|code| *code != 0).unwrap_or(1),
            Self::Cancelled => 130,
            Self::NotStarted(_) => 127,
            Self::Unknown(_) => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub exit: Exit,
    /// False when the terminal event could not be delivered, so the view may still show.
    pub closed: bool,
}

/// A view id derived from the program name, with `suffix` keeping launches distinct.
pub fn child_id(program: &str, suffix: u128) -> String {
    let stem = std::path::Path::new(program)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let safe: String = stem
        .chars()
        .take(40)
        .map(|c| {
            if is_identifier(c.encode_utf8(&mut [0; 4])) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe = if safe.is_empty() {
        "child".to_owned()
    } else {
        safe
    };
    format!("{safe}-{suffix}")
}

/// Keeps a character split across two reads whole.
#[derive(Default)]
struct Utf8Stream(Vec<u8>);

impl Utf8Stream {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.0.extend_from_slice(bytes);
        match std::str::from_utf8(&self.0) {
            Ok(text) => {
                let text = text.to_owned();
                self.0.clear();
                text
            }
            Err(error) if error.error_len().is_none() => {
                let tail = self.0.split_off(error.valid_up_to());
                let text = String::from_utf8_lossy(&self.0).into_owned();
                self.0 = tail;
                text
            }
            Err(_) => {
                let text = String::from_utf8_lossy(&self.0).into_owned();
                self.0.clear();
                text
            }
        }
    }

    fn finish(&mut self) -> String {
        let text = String::from_utf8_lossy(&self.0).into_owned();
        self.0.clear();
        text
    }
}

/// Output is tagged with the index of its stream, stdout or stderr.
type Chunk = (usize, String);

fn spawn_reader(index: usize, mut stream: impl Read + Send + 'static, sender: SyncSender<Chunk>) {
    let reader = move || {
        let mut decoder = Utf8Stream::default();
        let mut bytes = [0; READ_BYTES];
        loop {
            match stream.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let text = decoder.push(&bytes[..count]);
                    if !text.is_empty() && sender.send((index, text)).is_err() {
                        return;
                    }
                }
            }
        }
        let rest = decoder.finish();
        if !rest.is_empty() {
            let _ = sender.send((index, rest));
        }
    };
    // Without a reader the child still runs and still reports its real exit.
    let _ = std::thread::Builder::new()
        .name("crewdesk-launch-output".into())
        .spawn(reader);
}

/// Batches output into bounded, uniquely identified events.
struct Pump<'a> {
    sink: &'a dyn Sink,
    key: &'a ChildKey,
    sequence: u64,
    /// Complete lines waiting to be sent, each ending in a newline.
    buffer: String,
    /// The unfinished line of stdout and of stderr.
    partial: [String; 2],
    flushed: Instant,
    beat: Instant,
    /// With no parent there is no view, and the child must not run on unseen.
    parent_gone: bool,
}

impl<'a> Pump<'a> {
    fn new(sink: &'a dyn Sink, key: &'a ChildKey) -> Self {
        Self {
            sink,
            key,
            sequence: 0,
            buffer: String::new(),
            partial: Default::default(),
            flushed: Instant::now(),
            beat: Instant::now(),
            parent_gone: false,
        }
    }

    fn deliver(&mut self, event: Event) {
        let request = Request::Event {
            key: self.key.clone(),
            event,
        };
        // A lost line must not stop the child; its real exit is still reported later.
        if self
            .sink
            .send(request)
            .is_err_and(|error| error == PARENT_GONE)
        {
            self.parent_gone = true;
        }
    }

    fn heartbeat(&mut self) {
        if self.beat.elapsed() >= HEARTBEAT {
            self.beat = Instant::now();
            self.deliver(Event::State {
                state: ChildState::Running,
                message: None,
            });
        }
    }

    fn flush(&mut self) {
        self.flushed = Instant::now();
        // The daemon trims the end of an event and starts the next one on a new line, so
        // trailing blank lines wait for the line that follows them.
        let end = self.buffer.trim_end().len();
        if end == 0 {
            return;
        }
        let mut held = self.buffer.split_off(end);
        // The newline ending the last line sent is the one the daemon supplies.
        held.drain(..held.find('\n').map_or(held.len(), |newline| newline + 1));
        self.sequence += 1;
        let event = Event::Output {
            event_id: format!("o{}", self.sequence),
            text: std::mem::replace(&mut self.buffer, held),
        };
        self.deliver(event);
    }

    /// Takes one stream's text and keeps its unfinished line back: the daemon puts every
    /// event on lines of its own, so an event must not end inside a line.
    fn push(&mut self, stream: usize, text: &str) {
        let mut lines = std::mem::take(&mut self.partial[stream]);
        lines.push_str(text);
        // A final "\r" may be the first half of "\r\n": the next read decides.
        let seen = lines.strip_suffix('\r').unwrap_or(&lines);
        let rest = match seen.rfind(['\n', '\r']) {
            Some(end) => lines.split_off(end + 1),
            None => std::mem::take(&mut lines),
        };
        for line in lines.replace("\r\n", "\n").replace('\r', "\n").lines() {
            self.queue(line);
        }
        // An endless line is cut, so that what is held stays bounded.
        if rest.len() > MAX_CHUNK_BYTES {
            self.queue(rest.trim_end_matches('\r'));
        } else {
            self.partial[stream] = rest;
        }
    }

    /// Adds one whole line, first sending what waits when it would not fit one event.
    fn queue(&mut self, mut line: &str) {
        loop {
            let (head, rest) = line.split_at(line.floor_char_boundary(MAX_CHUNK_BYTES));
            if self.buffer.len() + head.len() > MAX_CHUNK_BYTES {
                self.flush();
            }
            // Only blank lines can still be waiting; an endless run of them is dropped.
            if self.buffer.len() + head.len() > MAX_CHUNK_BYTES {
                self.buffer.clear();
            }
            self.buffer.push_str(head);
            self.buffer.push('\n');
            if rest.is_empty() {
                return;
            }
            line = rest;
        }
    }

    /// The output has ended, so the unfinished lines are complete.
    fn finish(&mut self) {
        for stream in 0..self.partial.len() {
            let rest = std::mem::take(&mut self.partial[stream]);
            if !rest.is_empty() {
                self.queue(rest.trim_end_matches('\r'));
            }
        }
        self.flush();
    }

    fn flush_if_due(&mut self) {
        if self.flushed.elapsed() >= FLUSH_EVERY {
            self.flush();
        }
    }
}

fn kill_tree(child: &mut Child, root: Option<&crate::process_tree::Identity>) {
    #[cfg(windows)]
    if let Some(processes) = crate::agent_detection::live_tree_with(root, &[]) {
        for process in processes
            .iter()
            .rev()
            .filter(|p| p.identity.pid != child.id())
        {
            let _ = crate::process_tree::terminate(&process.identity);
        }
    }
    #[cfg(unix)]
    {
        let _ = root;
        // SAFETY: the child was started as the leader of its own process group, and this
        // only signals that group.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

fn send_final(sink: &dyn Sink, key: &ChildKey, outcome: Outcome) -> bool {
    for attempt in 0..FINAL_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(FINAL_RETRY);
        }
        let request = Request::Event {
            key: key.clone(),
            event: Event::Complete { outcome },
        };
        if sink.send(request).is_ok() {
            return true;
        }
    }
    false
}

fn not_started(sink: &dyn Sink, key: &ChildKey, reason: String) -> Report {
    let _ = sink.send(Request::Event {
        key: key.clone(),
        event: Event::Output {
            event_id: "start-error".into(),
            text: format!("Could not start: {reason}"),
        },
    });
    Report {
        closed: send_final(sink, key, Outcome::Failed),
        exit: Exit::NotStarted(reason),
    }
}

fn drain(receiver: &Receiver<Chunk>, pump: &mut Pump<'_>) {
    let deadline = Instant::now() + DRAIN_GRACE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(left) {
            Ok((stream, text)) => pump.push(stream, &text),
            Err(_) => break,
        }
    }
    pump.finish();
}

/// Follows the child until it exits. Returns its status and whether cancel was requested.
fn follow(
    child: &mut Child,
    receiver: &Receiver<Chunk>,
    pump: &mut Pump<'_>,
    cancel: &AtomicBool,
) -> (std::io::Result<ExitStatus>, bool) {
    let root = crate::process_tree::capture(child.id());
    let mut cancelled = false;
    loop {
        if !cancelled && (pump.parent_gone || cancel.load(Ordering::Acquire)) {
            cancelled = true;
            kill_tree(child, root.as_ref());
        }
        match receiver.recv_timeout(POLL) {
            Ok((stream, text)) => pump.push(stream, &text),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(POLL),
        }
        pump.flush_if_due();
        pump.heartbeat();
        match child.try_wait() {
            Ok(Some(status)) => return (Ok(status), cancelled),
            Ok(None) => {}
            Err(error) => return (Err(error), cancelled),
        }
    }
}

/// Runs `spec` to its real end. `Err` means the view could not be opened, and in that case
/// the program was not started.
pub fn run(
    spec: &Spec,
    sink: &dyn Sink,
    cancel: &AtomicBool,
    prepare: &dyn Fn(&mut Command) -> Result<(), String>,
) -> Result<Report, String> {
    let program = spec
        .argv
        .first()
        .filter(|program| !program.trim().is_empty())
        .ok_or("launch needs a program")?;
    sink.send(Request::Event {
        key: spec.key.clone(),
        event: Event::Start {
            agent: spec.agent.clone(),
            label: spec.label.clone().or_else(|| Some(program.clone())),
        },
    })?;
    let mut command = Command::new(program);
    command
        .args(&spec.argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The float is its window; a GUI launch must not also flash a console.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    if let Err(reason) = prepare(&mut command) {
        return Ok(not_started(sink, &spec.key, reason));
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Ok(not_started(sink, &spec.key, error.to_string())),
    };
    let (sender, receiver) = sync_channel(CHUNK_QUEUE);
    if let Some(stdout) = child.stdout.take() {
        spawn_reader(0, stdout, sender.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        spawn_reader(1, stderr, sender.clone());
    }
    drop(sender);
    let mut pump = Pump::new(sink, &spec.key);
    let (status, cancelled) = follow(&mut child, &receiver, &mut pump, cancel);
    drain(&receiver, &mut pump);
    if pump.parent_gone && status.is_ok() {
        return Ok(Report {
            exit: Exit::Cancelled,
            closed: true,
        });
    }
    let (exit, outcome) = match status {
        Err(error) => {
            // No exit was observed, so nothing is claimed; the view stays visible.
            let reason = error.to_string();
            let _ = sink.send(Request::Event {
                key: spec.key.clone(),
                event: Event::State {
                    state: ChildState::Error,
                    message: Some(format!("Lost track of the program: {reason}")),
                },
            });
            return Ok(Report {
                exit: Exit::Unknown(reason),
                closed: false,
            });
        }
        Ok(_) if cancelled => (Exit::Cancelled, Outcome::Cancelled),
        Ok(status) if status.success() => (Exit::Success, Outcome::Completed),
        Ok(status) => (Exit::Failed(status.code()), Outcome::Failed),
    };
    Ok(Report {
        exit,
        closed: send_final(sink, &spec.key, outcome),
    })
}

#[cfg(test)]
#[path = "subagent_launch_tests.rs"]
mod tests;
