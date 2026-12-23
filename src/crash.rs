//! Local crash records. A panic hook writes one small JSON file per panic to
//! `<CrewDesk home>/crashes`, and `crewdesk-hub doctor` lists them. Nothing leaves the
//! machine, and no environment, arguments or terminal contents are collected, although a
//! panic message can quote data the program was processing.
//!
//! The hook takes no lock and does nothing that can panic (a panic inside a hook aborts the
//! process), so any number of threads may panic at once. It then runs the previous hook.
//!
//! A caught panic is not a crash. Catch through [`catch_expected`] (a known way parsing
//! untrusted data fails; not recorded) or [`catch_handled`] (a bug the program survives;
//! recorded apart from crashes), never through `std::panic::catch_unwind` itself.

use serde_json::{Value, json};
use std::backtrace::Backtrace;
use std::cell::Cell;
use std::ffi::OsString;
use std::fmt::{Display, Write as _};
use std::io::{Read as _, Write as _};
use std::panic::{PanicHookInfo, UnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DIR_NAME: &str = "crashes";
/// Crash records kept; older ones are deleted.
pub const MAX_CRASHES: usize = 20;
/// Handled panics have their own allowance, so a repeating one cannot push out a crash.
pub const MAX_HANDLED: usize = 10;
/// No record is larger: every field is cut, and the control characters that JSON would
/// expand more than twofold are removed.
pub const MAX_RECORD_BYTES: u64 = 48 * 1024;
const MAX_MESSAGE: usize = 2 * 1024;
const MAX_BACKTRACE: usize = 16 * 1024;
const MAX_NAME: usize = 128;
const MAX_LOCATION: usize = 512;
const CRASH_PREFIX: &str = "crash-";
const HANDLED_PREFIX: &str = "handled-";

/// How the code running on this thread is caught.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caught {
    No,
    Handled,
    Expected,
}

thread_local! {
    static CAUGHT: Cell<Caught> = const { Cell::new(Caught::No) };
}

/// Restores the previous mark, so the innermost wrapper wins and nesting is safe.
struct Mark(Caught);

impl Mark {
    fn new(caught: Caught) -> Self {
        Self(CAUGHT.replace(caught))
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        CAUGHT.set(self.0);
    }
}

pub(crate) fn caught() -> Caught {
    CAUGHT.try_with(Cell::get).unwrap_or(Caught::No)
}

/// `catch_unwind` for an expected failure, such as a parser fed untrusted data. A panic
/// inside is not recorded.
pub fn catch_expected<R>(f: impl FnOnce() -> R + UnwindSafe) -> std::thread::Result<R> {
    let _mark = Mark::new(Caught::Expected);
    std::panic::catch_unwind(f)
}

/// `catch_unwind` for a bug the program survives. A panic inside is recorded as handled,
/// which doctor does not report as a crash.
pub fn catch_handled<R>(f: impl FnOnce() -> R + UnwindSafe) -> std::thread::Result<R> {
    let _mark = Mark::new(Caught::Handled);
    std::panic::catch_unwind(f)
}

/// Install the hook in a process running the CLI or the hub, named from its arguments.
pub fn install_cli() {
    install(cli_role(
        &std::env::args_os().skip(1).collect::<Vec<OsString>>(),
    ));
}

fn cli_role(args: &[OsString]) -> &'static str {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("__server") => "hub",
        Some("server") if args.len() == 1 => "hub",
        Some("__remote-api") => "remote-api",
        Some("mcp") => "mcp",
        _ => "cli",
    }
}

/// Install the hook. Call once, first thing in `main`. Without valid CrewDesk paths there
/// is nowhere to write; `run` reports that error itself.
pub fn install(role: &'static str) {
    // Resolved now: path validation is not something to run inside a panic hook.
    let Ok(paths) = crate::brand::paths() else {
        return;
    };
    let dir = paths.home.join(DIR_NAME);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        on_panic(&dir, role, info);
        previous(info);
    }));
}

fn on_panic(dir: &Path, role: &str, info: &PanicHookInfo<'_>) {
    let handled = match caught() {
        Caught::Expected => return,
        Caught::Handled => true,
        Caught::No => false,
    };
    let message = info
        .payload_as_str()
        .unwrap_or("(the panic payload is not text)");
    if !handled && closed_output(message) {
        return;
    }
    let thread = std::thread::current();
    write_record(
        dir,
        &Panic {
            role,
            thread: thread.name().unwrap_or("<unnamed>"),
            location: &info
                .location()
                .map(|at| bounded(at, MAX_LOCATION))
                .unwrap_or_default(),
            message,
            backtrace: &Backtrace::force_capture(),
            handled,
        },
    );
}

/// std's `print!` panics when the reader of a pipe has left (`crewdesk-hub ... | head`).
/// The consumer went away; the program did not crash.
fn closed_output(message: &str) -> bool {
    let closed: &[&str] = if cfg!(windows) {
        &["(os error 109)", "(os error 232)"]
    } else {
        &["(os error 32)"]
    };
    message
        .strip_prefix("failed printing to ")
        .is_some_and(|error| closed.iter().any(|code| error.ends_with(code)))
}

struct Panic<'a> {
    role: &'a str,
    thread: &'a str,
    location: &'a str,
    message: &'a str,
    backtrace: &'a dyn Display,
    handled: bool,
}

/// Write one record and delete the oldest of its kind. Failures are ignored: there is
/// nobody to report them to.
fn write_record(dir: &Path, panic: &Panic<'_>) {
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let millis = now_ms();
    let record = json!({
        "time_unix_ms": millis,
        "time": utc(millis),
        "version": env!("CARGO_PKG_VERSION"),
        "role": bounded(panic.role, MAX_NAME),
        "pid": std::process::id(),
        "thread": bounded(panic.thread, MAX_NAME),
        "location": bounded(panic.location, MAX_LOCATION),
        "message": bounded(panic.message, MAX_MESSAGE),
        "handled": panic.handled,
        "backtrace": bounded(panic.backtrace, MAX_BACKTRACE),
    });
    let Ok(bytes) = serde_json::to_vec_pretty(&record) else {
        return;
    };
    let (prefix, keep) = if panic.handled {
        (HANDLED_PREFIX, MAX_HANDLED)
    } else {
        (CRASH_PREFIX, MAX_CRASHES)
    };
    // Thirteen digits keep name order equal to time order.
    let name = format!(
        "{prefix}{millis:013}-{}-{:04}.json",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    if create(dir, &name, &bytes).is_ok() {
        // Whoever lists last sees every file, so concurrent writers cannot exceed the limit.
        for (_, old) in files(dir, prefix).unwrap_or_default().iter().skip(keep) {
            let _ = std::fs::remove_file(old);
        }
    }
}

fn create(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(dir.join(name))?.write_all(bytes)
}

/// Record files of one kind with their times, newest first.
fn files(dir: &Path, prefix: &str) -> std::io::Result<Vec<(u64, PathBuf)>> {
    let mut found: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let rest = name.strip_prefix(prefix)?.strip_suffix(".json")?;
            let millis = rest.split('-').next()?.parse().ok()?;
            Some((millis, entry.path()))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    Ok(found)
}

/// One stored panic as doctor reports it. The text is cut and cleaned again on reading:
/// the file is only data.
#[derive(Debug)]
pub(crate) struct Record {
    pub path: PathBuf,
    pub time_unix_ms: u64,
    pub handled: bool,
    pub version: String,
    pub role: String,
    pub thread: String,
    pub location: String,
    pub message: String,
}

/// Every stored record, newest first. A missing directory means none.
pub(crate) fn records(dir: &Path) -> std::io::Result<Vec<Record>> {
    let mut all = Vec::new();
    for (prefix, keep, handled) in [
        (CRASH_PREFIX, MAX_CRASHES, false),
        (HANDLED_PREFIX, MAX_HANDLED, true),
    ] {
        let found = match files(dir, prefix) {
            Ok(found) => found,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(all),
            Err(error) => return Err(error),
        };
        for (time_unix_ms, path) in found.into_iter().take(keep) {
            let value = read(&path);
            let field = |name: &str, max| {
                value
                    .as_ref()
                    .and_then(|v| v[name].as_str())
                    .map(|text| bounded(text, max))
                    .unwrap_or_default()
            };
            all.push(Record {
                version: field("version", MAX_NAME),
                role: field("role", MAX_NAME),
                thread: field("thread", MAX_NAME),
                location: field("location", MAX_LOCATION),
                message: if value.is_some() {
                    field("message", MAX_MESSAGE)
                } else {
                    "(unreadable record)".into()
                },
                path,
                time_unix_ms,
                handled,
            });
        }
    }
    all.sort_by_key(|record| std::cmp::Reverse(record.time_unix_ms));
    Ok(all)
}

fn read(path: &Path) -> Option<Value> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_RECORD_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

pub(crate) fn utc(millis: u64) -> String {
    crate::inbox::rfc3339_utc(millis / 1000, (millis % 1000) as u32)
}

/// `value` as at most `max` bytes of text, without control characters other than newlines.
fn bounded(value: impl Display, max: usize) -> String {
    struct Cut {
        text: String,
        max: usize,
    }
    impl std::fmt::Write for Cut {
        fn write_str(&mut self, part: &str) -> std::fmt::Result {
            for c in part.chars() {
                let c = if c == '\n' || !c.is_control() { c } else { ' ' };
                if self.text.len() + c.len_utf8() > self.max {
                    return Err(std::fmt::Error);
                }
                self.text.push(c);
            }
            Ok(())
        }
    }
    let mut cut = Cut {
        text: String::new(),
        max,
    };
    // The error only stops the formatting at the limit.
    let _ = write!(cut, "{value}");
    cut.text
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("crewdesk-crash-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(dir: &Path, message: &str, handled: bool) {
        write_record(
            dir,
            &Panic {
                role: "cli",
                thread: "worker",
                location: "src\\x.rs:1:2",
                message,
                backtrace: &message,
                handled,
            },
        );
    }

    #[test]
    fn records_are_bounded_in_size_and_number_and_keep_kinds_apart() {
        let dir = TempDir::new("bounds");
        // Backslashes and newlines are what JSON expands the most among kept characters.
        let huge = "\\\"\n\u{1b}區".repeat(20_000);
        write(&dir.0, "first crash", false);
        for _ in 0..MAX_HANDLED + 3 {
            write(&dir.0, &huge, true);
        }
        let kept = records(&dir.0).unwrap();
        assert_eq!(kept.iter().filter(|r| r.handled).count(), MAX_HANDLED);
        assert!(kept.iter().any(|r| r.message == "first crash"));
        for _ in 0..MAX_CRASHES + 3 {
            write(&dir.0, &huge, false);
        }
        let entries: Vec<_> = std::fs::read_dir(&dir.0).unwrap().flatten().collect();
        assert_eq!(entries.len(), MAX_CRASHES + MAX_HANDLED);
        for entry in entries {
            let size = entry.metadata().unwrap().len();
            assert!(size <= MAX_RECORD_BYTES, "{size}");
        }
        let kept = records(&dir.0).unwrap();
        assert_eq!(kept.len(), MAX_CRASHES + MAX_HANDLED);
        assert!(!kept.iter().any(|r| r.message == "first crash"));
        assert!(kept.iter().all(|r| r.message.len() <= MAX_MESSAGE));
        assert!(!kept[0].message.contains('\u{1b}'));
        assert_eq!(kept[0].location, "src\\x.rs:1:2");
    }

    #[test]
    fn missing_directory_is_empty_and_a_damaged_record_is_still_listed() {
        let dir = TempDir::new("damaged");
        assert!(records(&dir.0).unwrap().is_empty());
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("crash-0000000000001-1-0000.json"), "{\"mess").unwrap();
        std::fs::write(dir.0.join("notes.txt"), "not a record").unwrap();
        let kept = records(&dir.0).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].message, "(unreadable record)");
        assert_eq!(kept[0].time_unix_ms, 1);
    }

    #[test]
    fn an_unwritable_directory_is_ignored() {
        let dir = TempDir::new("unwritable");
        std::fs::write(&dir.0, "a file where the directory should be").unwrap();
        write(&dir.0, "nowhere to go", false);
        let _ = std::fs::remove_file(&dir.0);
    }

    #[test]
    fn a_closed_output_pipe_is_not_a_crash() {
        let code = if cfg!(windows) { 232 } else { 32 };
        assert!(closed_output(&format!(
            "failed printing to stdout: gone (os error {code})"
        )));
        assert!(!closed_output(
            "failed printing to stdout: disk full (os error 28)"
        ));
        assert!(!closed_output(&format!("boom (os error {code})")));
    }

    #[test]
    fn roles_follow_the_first_argument() {
        let role = |args: &[&str]| cli_role(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(role(&["__server"]), "hub");
        assert_eq!(role(&["server"]), "hub");
        assert_eq!(role(&["server", "stop"]), "cli");
        assert_eq!(role(&["mcp", "serve"]), "mcp");
        assert_eq!(role(&["__remote-api"]), "remote-api");
        assert_eq!(role(&[]), "cli");
    }

    #[test]
    fn marks_nest_and_are_restored() {
        assert_eq!(caught(), Caught::No);
        let seen = catch_handled(|| {
            let inner = catch_expected(caught).unwrap();
            (inner, caught())
        })
        .unwrap();
        assert_eq!(seen, (Caught::Expected, Caught::Handled));
        assert_eq!(caught(), Caught::No);
        // A contained vt100 panic costs the pane its history, so it leaves a record.
        let mut parser = vt100::Parser::new(5, 3, 0);
        assert_eq!(
            crate::server::contain_vt(&mut parser, 5, 3, 0, |_| caught()),
            Some(Caught::Handled)
        );
    }

    /// A raw `catch_unwind` would let the hook report a survived panic as a crash.
    #[test]
    fn every_catch_in_the_source_is_marked() {
        fn scan(dir: &Path, raw: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    scan(&path, raw);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && !path.ends_with("crash.rs")
                    && std::fs::read_to_string(&path)
                        .unwrap()
                        .contains("catch_unwind(")
                {
                    raw.push(path);
                }
            }
        }
        let mut raw = Vec::new();
        scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut raw);
        assert!(
            raw.is_empty(),
            "use crash::catch_handled or catch_expected: {raw:?}"
        );
    }
}
