//! A child agent process spoken to over stdio, one JSON value per line.
use crate::event::{Codec, Event, LaunchOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Longest accepted stdout line. Longer lines are dropped and reported, never buffered.
pub const MAX_LINE: usize = 4 * 1024 * 1024;
/// Bytes of stderr kept for diagnostics (the most recent ones).
pub const STDERR_TAIL: usize = 64 * 1024;
/// Stdout lines buffered between the reader thread and the caller. When the caller stops
/// reading (blocked writing to the agent, or waiting on its own lock), the reader blocks too,
/// and the agent blocks on its stdout pipe: memory stays bounded instead of growing with output.
pub const LINE_QUEUE: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    Line(String),
    /// A line over [`MAX_LINE`] bytes was skipped.
    Overlong {
        bytes: usize,
    },
    /// A line that is not UTF-8 was skipped.
    NotUtf8,
    /// stdout closed: the agent exited or closed its output.
    Eof,
}

pub struct Transport {
    child: Child,
    killer: Killer,
    stdin: Option<ChildStdin>,
    rx: Receiver<Incoming>,
    stderr: Arc<Mutex<Vec<u8>>>,
    eof: bool,
}

impl Transport {
    /// Start `program args...` in `cwd` with piped stdio and no shell.
    pub fn spawn(program: &Path, args: &[String], cwd: &Path) -> io::Result<Self> {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // A protocol agent is not a CrewDesk pane process: do not let it report into the
        // caller's hub pane or think it is nested inside another Claude Code session.
        for (key, _) in std::env::vars_os() {
            let upper = key.to_string_lossy().to_ascii_uppercase();
            if [
                "CREWDESK_",
                "CREW_",
                "TMUXLIKE",
                "CLAUDECODE",
                "CLAUDE_CODE_ENTRYPOINT",
            ]
            .iter()
            .any(|prefix| upper.starts_with(prefix))
            {
                command.env_remove(&key);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let killer = Killer::new(&child);
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr_pipe = child.stderr.take().expect("piped stderr");
        let (tx, rx) = mpsc::sync_channel(LINE_QUEUE);
        std::thread::spawn(move || read_lines(BufReader::new(stdout), MAX_LINE, &tx));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&stderr);
        std::thread::spawn(move || keep_tail(stderr_pipe, &sink, STDERR_TAIL));
        Ok(Self {
            child,
            killer,
            stdin,
            rx,
            stderr,
            eof: false,
        })
    }

    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "stdin closed"))?;
        stdin.write_all(line.as_bytes())?;
        stdin.write_all(b"\n")?;
        stdin.flush()
    }

    /// Next stdout item, or `Err(Timeout)` when nothing arrived within `timeout`.
    pub fn recv_timeout(&mut self, timeout: Duration) -> Result<Incoming, RecvTimeoutError> {
        if self.eof {
            return Ok(Incoming::Eof);
        }
        match self.rx.recv_timeout(timeout) {
            Ok(Incoming::Eof) | Err(RecvTimeoutError::Disconnected) => {
                self.eof = true;
                Ok(Incoming::Eof)
            }
            other => other,
        }
    }

    /// Close the agent's stdin (end of input for stream-json agents).
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    pub fn stderr_tail(&self) -> String {
        let bytes = self.stderr.lock().map(|b| b.clone()).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// A handle that ends this agent's process tree from any thread, without blocking.
    pub fn killer(&self) -> Killer {
        self.killer.clone()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// Wait up to `grace` for a clean exit, then kill.
    pub fn shutdown(&mut self, grace: Duration) -> Option<ExitStatus> {
        self.close_stdin();
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.kill_tree();
        self.child.wait().ok()
    }

    fn kill_tree(&mut self) {
        self.killer.kill();
        let _ = self.child.kill();
    }
}

/// Ends an agent and every process it started, from any thread, without waiting.
///
/// On Windows the agent runs in a job object with `KILL_ON_JOB_CLOSE`: `kill` terminates the
/// job, and when the last handle closes (also when the owning process exits or crashes, since
/// `std::process::exit` runs no destructors) Windows ends the tree by itself. `Child::kill`
/// alone would leave an agent's shells and node grandchildren holding the pipes open.
#[derive(Clone)]
pub struct Killer {
    pid: u32,
    #[cfg(windows)]
    job: Option<Arc<job::Job>>,
}

impl Killer {
    fn new(child: &Child) -> Self {
        Self {
            pid: child.id(),
            #[cfg(windows)]
            job: job::Job::contain(child).map(Arc::new),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Terminate the tree. Never blocks on the agent; safe to call under a lock and repeatedly.
    pub fn kill(&self) {
        #[cfg(windows)]
        {
            if let Some(job) = &self.job {
                job.terminate();
                return;
            }
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = Command::new("taskkill")
                .args(["/PID", &self.pid.to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = Command::new("kill")
                .args(["-9", &self.pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    pub(super) struct Job(HANDLE);

    // SAFETY: a job handle is a kernel object handle; Windows allows using it from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        /// Put `child` in a new kill-on-close job. `None` leaves it unconfined (then `kill`
        /// falls back to `taskkill /T`).
        pub(super) fn contain(child: &Child) -> Option<Self> {
            // SAFETY: an anonymous job with only LimitFlags set; the child handle is valid for
            // the life of `child`. Every failure closes what was created and returns None.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = Job(handle);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let limited = SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) != 0;
                if !limited || AssignProcessToJobObject(job.0, child.as_raw_handle()) == 0 {
                    return None;
                }
                Some(job)
            }
        }

        pub(super) fn terminate(&self) {
            // SAFETY: the handle is open until Drop.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closes the handle opened in `contain`; KILL_ON_JOB_CLOSE ends the tree.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.kill_tree();
            let _ = self.child.wait();
        }
    }
}

fn read_lines(mut reader: impl BufRead, max: usize, tx: &mpsc::SyncSender<Incoming>) {
    let mut line = Vec::new();
    loop {
        line.clear();
        match read_bounded_line(&mut reader, &mut line, max) {
            Ok(None) => break,
            Ok(Some(total)) if total > max => {
                if tx.send(Incoming::Overlong { bytes: total }).is_err() {
                    return;
                }
            }
            Ok(Some(_)) => {
                while matches!(line.last(), Some(b'\n' | b'\r')) {
                    line.pop();
                }
                let item = match String::from_utf8(std::mem::take(&mut line)) {
                    Ok(text) if text.trim().is_empty() => continue,
                    Ok(text) => Incoming::Line(text),
                    Err(_) => Incoming::NotUtf8,
                };
                if tx.send(item).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = tx.send(Incoming::Eof);
}

/// Read one line into `buf`, keeping at most `max` bytes. Returns the full line length, or
/// `None` at EOF with nothing read.
fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<Option<usize>> {
    let mut total = 0usize;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok((total > 0).then_some(total));
        }
        let (take, done) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        let room = max.saturating_sub(buf.len());
        buf.extend_from_slice(&chunk[..take.min(room)]);
        total += take;
        reader.consume(take);
        if done {
            return Ok(Some(total));
        }
    }
}

fn keep_tail(mut pipe: impl Read, sink: &Mutex<Vec<u8>>, limit: usize) {
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut kept) = sink.lock() {
                    kept.extend_from_slice(&buf[..n]);
                    if kept.len() > limit {
                        let cut = kept.len() - limit;
                        kept.drain(..cut);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

/// Which way a recorded line went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Written by CrewDesk to the agent's stdin.
    ToAgent,
    /// Read from the agent's stdout.
    FromAgent,
}

/// A codec bound to a running agent: decoded replies are written back automatically.
pub struct Session {
    pub codec: Box<dyn Codec + Send>,
    pub transport: Transport,
    /// Every line in both directions, when recording is on (for fixtures).
    pub record: Option<Vec<(Direction, String)>>,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Events(Vec<Event>),
    Timeout,
    /// stdout closed. Carries the codec's [`Codec::on_eof`] events.
    Exited(Vec<Event>),
}

impl Session {
    pub fn start(
        codec: Box<dyn Codec + Send>,
        program: &Path,
        opts: &LaunchOptions,
        record: bool,
    ) -> io::Result<Self> {
        let args = codec.launch_args(opts);
        let transport = Transport::spawn(program, &args, &opts.cwd)?;
        let mut session = Self {
            codec,
            transport,
            record: record.then(Vec::new),
        };
        let lines = session.codec.start(opts);
        session.send(lines)?;
        Ok(session)
    }

    /// Write lines produced by a codec call (prompt, permission reply, interrupt).
    pub fn send(&mut self, lines: Vec<String>) -> io::Result<()> {
        for line in lines {
            self.transport.write_line(&line)?;
            if let Some(record) = self.record.as_mut() {
                record.push((Direction::ToAgent, line));
            }
        }
        Ok(())
    }

    /// Wait up to `timeout` for one stdout item and decode it. A failed reply write is
    /// reported as a fatal `Error` after the decoded events, never instead of them.
    pub fn step(&mut self, timeout: Duration) -> Step {
        let line = match self.transport.recv_timeout(timeout) {
            Err(_) => return Step::Timeout,
            Ok(Incoming::Eof) => return Step::Exited(self.codec.on_eof()),
            // A skipped line may have been a request the agent now waits on forever.
            Ok(Incoming::Overlong { bytes }) => {
                return Step::Events(vec![Event::Error {
                    message: format!(
                        "agent wrote a {bytes}-byte line over the {MAX_LINE}-byte limit"
                    ),
                    fatal: true,
                }]);
            }
            Ok(Incoming::NotUtf8) => {
                return Step::Events(vec![Event::Error {
                    message: "skipped a stdout line that is not UTF-8".into(),
                    fatal: false,
                }]);
            }
            Ok(Incoming::Line(line)) => line,
        };
        if let Some(record) = self.record.as_mut() {
            record.push((Direction::FromAgent, line.clone()));
        }
        let mut decoded = self.codec.decode(&line);
        if let Err(e) = self.send(std::mem::take(&mut decoded.replies)) {
            decoded.events.push(Event::Error {
                message: format!("write to agent failed: {e}"),
                fatal: true,
            });
        }
        Step::Events(decoded.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(input: &[u8], max: usize) -> Vec<Incoming> {
        let (tx, rx) = mpsc::sync_channel(1024);
        read_lines(io::Cursor::new(input.to_vec()), max, &tx);
        drop(tx);
        rx.into_iter().collect()
    }

    #[test]
    fn splits_lines_and_strips_crlf() {
        assert_eq!(
            lines(b"{\"a\":1}\r\n\n{\"b\":2}", 64),
            vec![
                Incoming::Line("{\"a\":1}".into()),
                Incoming::Line("{\"b\":2}".into()),
                Incoming::Eof
            ]
        );
    }

    #[test]
    fn overlong_and_invalid_lines_are_reported_not_kept() {
        let mut input = vec![b'x'; 40];
        input.extend_from_slice(b"\n\xff\xfe\nok\n");
        assert_eq!(
            lines(&input, 16),
            vec![
                Incoming::Overlong { bytes: 41 },
                Incoming::NotUtf8,
                Incoming::Line("ok".into()),
                Incoming::Eof
            ]
        );
    }

    #[test]
    fn stderr_tail_keeps_the_end() {
        let sink = Mutex::new(Vec::new());
        keep_tail(io::Cursor::new(b"0123456789".to_vec()), &sink, 4);
        assert_eq!(sink.lock().unwrap().as_slice(), b"6789");
    }

    #[test]
    fn spawned_process_output_reaches_eof() {
        let mut t = Transport::spawn(
            Path::new("rustc"),
            &["--version".to_owned()],
            &std::env::temp_dir(),
        )
        .expect("rustc on PATH");
        let first = t.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(
            matches!(first, Incoming::Line(ref l) if l.starts_with("rustc ")),
            "{first:?}"
        );
        assert_eq!(
            t.recv_timeout(Duration::from_secs(30)).unwrap(),
            Incoming::Eof
        );
        assert!(t.shutdown(Duration::from_secs(10)).is_some());
    }

    #[test]
    fn killer_ends_a_running_child() {
        // `rustc -` reads a crate from stdin and so waits until killed.
        let mut t = Transport::spawn(Path::new("rustc"), &["-".to_owned()], &std::env::temp_dir())
            .expect("rustc on PATH");
        let killer = t.killer();
        assert!(killer.pid() > 0);
        assert!(t.try_wait().unwrap().is_none());
        killer.kill();
        killer.kill();
        let deadline = Instant::now() + Duration::from_secs(20);
        while t.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "child still running after kill");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
