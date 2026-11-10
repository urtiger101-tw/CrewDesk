//! Diagnostic log behind the `log!` macro: one lazily opened append handle, one rotation to
//! `<log>.1` above 8 MiB. Writes go nowhere unless `CREWDESK_LOG` names a file, and a failing
//! write is dropped silently so that logging can never panic a server thread.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// The log is moved to `<log>.1` before a line would take it past this size.
pub(crate) const ROTATE_BYTES: u64 = 8 * 1024 * 1024;

/// The one lazily opened append handle. It follows the configured path and is dropped on any
/// write error, so the next line reopens the file.
#[derive(Default)]
pub(crate) struct LogSink {
    open: Option<OpenLog>,
}

struct OpenLog {
    path: PathBuf,
    file: File,
    len: u64,
}

static SINK: Mutex<LogSink> = Mutex::new(LogSink { open: None });

/// Append one line `[<epoch ms>] <message>` to `$CREWDESK_LOG`. Does nothing when no log path
/// is configured, and never panics.
pub(crate) fn write(args: fmt::Arguments<'_>) {
    write_to(&mut lock_sink(), configured_path(), args);
}

/// Append one line through `sink` to `path`. `None` writes nothing.
pub(crate) fn write_to(sink: &mut LogSink, path: Option<&Path>, args: fmt::Arguments<'_>) {
    let Some(path) = path else { return };
    sink.append(path, args);
}

fn configured_path() -> Option<&'static Path> {
    crate::brand::paths().ok()?.log.as_deref()
}

/// Lock the sink; a poisoned lock is recovered so logging never panics a caller.
fn lock_sink() -> MutexGuard<'static, LogSink> {
    SINK.lock().unwrap_or_else(|e| e.into_inner())
}

fn format_line(args: fmt::Arguments<'_>) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("[{millis}] {args}\n")
}

impl LogSink {
    fn append(&mut self, path: &Path, args: fmt::Arguments<'_>) {
        let line = format_line(args);
        let needed = line.len() as u64;
        if self
            .open
            .as_ref()
            .is_none_or(|open| open.path.as_path() != path)
        {
            self.open = OpenLog::open(path);
        }
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if open.len > 0 && open.len + needed > ROTATE_BYTES {
            self.open = None;
            self.open = rotate(path);
        }
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if open.file.write_all(line.as_bytes()).is_ok() {
            open.len += needed;
        } else {
            self.open = None;
        }
    }
}

impl OpenLog {
    fn open(path: &Path) -> Option<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        Some(Self {
            path: path.to_path_buf(),
            file,
            len,
        })
    }
}

/// Replace `<path>.1` with the current log and start a new one. If the move fails, the current
/// log is removed instead so the file still stays bounded.
fn rotate(path: &Path) -> Option<OpenLog> {
    let backup = with_suffix(path, ".1");
    let _ = fs::remove_file(&backup);
    if fs::rename(path, &backup).is_err() {
        let _ = fs::remove_file(path);
    }
    OpenLog::open(path)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// A fresh directory under the system temp dir, removed when the guard drops.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("crewdesk-logging-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, file: &str) -> PathBuf {
            self.0.join(file)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn appends_line_with_epoch_millis_prefix() {
        let dir = TempDir::new("prefix");
        let log = dir.path("crewdesk.log");
        let mut sink = LogSink::default();

        write_to(&mut sink, Some(&log), format_args!("hello {}", 42));

        let text = fs::read_to_string(&log).unwrap();
        let rest = text
            .strip_suffix(" hello 42\n")
            .expect("line ends with message");
        let millis = rest
            .strip_prefix('[')
            .and_then(|r| r.strip_suffix(']'))
            .expect("line is [<millis>] <message>");
        assert!(millis.parse::<u128>().unwrap() > 0);
    }

    #[test]
    fn appends_in_order_through_one_handle() {
        let dir = TempDir::new("order");
        let log = dir.path("crewdesk.log");
        let mut sink = LogSink::default();

        write_to(&mut sink, Some(&log), format_args!("first"));
        write_to(&mut sink, Some(&log), format_args!("second"));

        let text = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("] first"));
        assert!(lines[1].ends_with("] second"));
    }

    #[test]
    fn no_output_when_no_log_path_is_set() {
        let dir = TempDir::new("no-path");
        let mut sink = LogSink::default();

        write_to(&mut sink, None, format_args!("dropped"));

        assert!(sink.open.is_none());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn rotates_once_when_next_line_would_pass_eight_mib() {
        let dir = TempDir::new("rotate");
        let log = dir.path("crewdesk.log");
        let backup = dir.path("crewdesk.log.1");
        fs::write(&log, vec![b'x'; ROTATE_BYTES as usize]).unwrap();
        let mut sink = LogSink::default();

        write_to(&mut sink, Some(&log), format_args!("after rotation"));

        assert_eq!(fs::metadata(&backup).unwrap().len(), ROTATE_BYTES);
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.ends_with("] after rotation\n"));
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn rotation_replaces_an_existing_backup() {
        let dir = TempDir::new("rotate-replace");
        let log = dir.path("crewdesk.log");
        let backup = dir.path("crewdesk.log.1");
        fs::write(&backup, "old backup").unwrap();
        fs::write(&log, vec![b'x'; ROTATE_BYTES as usize]).unwrap();
        let mut sink = LogSink::default();

        write_to(&mut sink, Some(&log), format_args!("new"));

        assert_eq!(fs::metadata(&backup).unwrap().len(), ROTATE_BYTES);
    }

    #[test]
    fn does_not_rotate_below_the_threshold() {
        let dir = TempDir::new("no-rotate");
        let log = dir.path("crewdesk.log");
        // Headroom for one short line; the threshold check counts the whole line.
        fs::write(&log, vec![b'x'; (ROTATE_BYTES - 1024) as usize]).unwrap();
        let mut sink = LogSink::default();

        write_to(&mut sink, Some(&log), format_args!("x"));

        assert!(!dir.path("crewdesk.log.1").exists());
    }

    #[test]
    fn unwritable_path_is_dropped_without_panic() {
        let dir = TempDir::new("unwritable");
        let mut sink = LogSink::default();

        write_to(
            &mut sink,
            Some(&dir.0),
            format_args!("cannot open a directory"),
        );

        assert!(sink.open.is_none());
    }

    #[test]
    fn poisoned_sink_lock_is_recovered() {
        let _ = std::thread::spawn(|| {
            let _guard = SINK.lock().unwrap();
            panic!("poison the sink lock");
        })
        .join();

        let _sink = lock_sink();
    }
}
