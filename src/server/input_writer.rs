//! A bounded, per-pane FIFO. The worker is the sole owner of the PTY writer.
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

// The wire can carry a 64 MiB input, plus bracketed-paste delimiters.
const MAX_BYTES: usize = 128 * 1024 * 1024;
const MAX_MESSAGES: usize = 128;

struct Job {
    id: u64,
    bytes: Vec<u8>,
    result: mpsc::Sender<io::Result<()>>,
}

#[derive(Default)]
struct Pending {
    queue: VecDeque<Job>,
    active: Option<u64>,
    bytes: usize,
    messages: usize,
    next_id: u64,
    last_enqueue: Option<Instant>,
    last_enter: Option<u64>,
    last_enter_ms: Option<u64>,
    /// The active job whose write a completion timeout is cancelling. Only that job's
    /// failure is recoverable; the worker clears it before it can pop the next job.
    cancelling: Option<u64>,
    /// Permanently dead: the last handle was dropped or a write really failed.
    closed: bool,
}

struct Shared {
    pending: Mutex<Pending>,
    ready: Condvar,
    handles: AtomicUsize,
    exited: Arc<AtomicBool>,
    #[cfg(windows)]
    thread: Mutex<Option<std::os::windows::io::OwnedHandle>>,
}

/// Enqueue-only handle; writing or flushing never waits for the underlying PTY.
pub(crate) struct QueuedWriter {
    shared: Arc<Shared>,
}

pub(crate) struct Receipt {
    shared: Weak<Shared>,
    id: u64,
    result: mpsc::Receiver<io::Result<()>>,
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "pane input unavailable")
}

/// Whether a write error is the cancellation a completion timeout requested.
#[cfg(windows)]
fn cancellation_error(error: &io::Error) -> bool {
    // ERROR_OPERATION_ABORTED, returned by a write that CancelSynchronousIo interrupted.
    error.raw_os_error() == Some(995)
}

/// Whether a write error is the cancellation a completion timeout requested.
#[cfg(not(windows))]
fn cancellation_error(_error: &io::Error) -> bool {
    // No cancellation is issued here, so any error while cancelling ends only that write.
    true
}

impl QueuedWriter {
    /// Snapshot only when no input is queued or currently being written.
    pub(crate) fn idle_activity(&self) -> Option<(u64, Option<Instant>)> {
        let pending = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        (!pending.closed && pending.messages == 0)
            .then_some((pending.next_id, pending.last_enqueue))
    }

    pub(crate) fn new(mut raw: Box<dyn Write + Send>) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            ready: Condvar::new(),
            handles: AtomicUsize::new(1),
            exited: Arc::new(AtomicBool::new(false)),
            #[cfg(windows)]
            thread: Mutex::new(None),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("pane-input".into())
            .spawn(move || {
                struct Exit(Arc<AtomicBool>);
                impl Drop for Exit {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::Release);
                    }
                }
                let _exit = Exit(Arc::clone(&worker.exited));
                loop {
                    let mut pending = worker.pending.lock().unwrap_or_else(|e| e.into_inner());
                    while pending.queue.is_empty() && !pending.closed {
                        pending = worker
                            .ready
                            .wait(pending)
                            .unwrap_or_else(|e| e.into_inner());
                    }
                    if pending.closed {
                        break;
                    }
                    let job = pending.queue.pop_front().unwrap();
                    pending.active = Some(job.id);
                    drop(pending);
                    let result = raw.write_all(&job.bytes).and_then(|()| raw.flush());
                    let mut pending = worker.pending.lock().unwrap_or_else(|e| e.into_inner());
                    // Cleared under the lock before the next pop, so a cancel aimed at this
                    // job can never hit a later job's write (see `Shared::cancel`).
                    let cancelled = pending.cancelling == Some(job.id);
                    if cancelled {
                        pending.cancelling = None;
                    }
                    if let Err(error) = &result {
                        crate::log!("PTY input writer failed: {:?}", error.kind());
                    }
                    pending.active = None;
                    pending.last_enqueue = Some(Instant::now());
                    pending.bytes -= job.bytes.len();
                    pending.messages -= 1;
                    let recoverable = cancelled
                        && match &result {
                            Ok(()) => true,
                            Err(error) => cancellation_error(error),
                        };
                    let failed = pending.closed || (result.is_err() && !recoverable);
                    let _ = job.result.send(if failed || result.is_err() {
                        Err(unavailable())
                    } else {
                        Ok(())
                    });
                    if failed {
                        pending.closed = true;
                        for job in pending.queue.drain(..) {
                            let _ = job.result.send(Err(unavailable()));
                        }
                        pending.bytes = 0;
                        pending.messages = 0;
                        break;
                    }
                }
            })?;
        #[cfg(windows)]
        {
            use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
            use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            let mut duplicate = std::ptr::null_mut();
            // SAFETY: pseudo process handles refer to this process, thread is a live owned
            // JoinHandle, and duplicate points to writable storage for the new handle.
            let ok = unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    thread.as_raw_handle() as _,
                    GetCurrentProcess(),
                    &mut duplicate,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            if ok == 0 {
                let mut pending = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
                pending.closed = true;
                shared.ready.notify_one();
                return Err(io::Error::last_os_error());
            }
            // SAFETY: DuplicateHandle succeeded and transferred ownership of this handle.
            let duplicate = unsafe { OwnedHandle::from_raw_handle(duplicate as _) };
            *shared.thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(duplicate);
        }
        drop(thread);
        Ok(Self { shared })
    }

    pub(crate) fn submit(&self, bytes: Vec<u8>) -> io::Result<Receipt> {
        let mut pending = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if pending.closed {
            return Err(unavailable());
        }
        if pending.messages >= MAX_MESSAGES || bytes.len() > MAX_BYTES.saturating_sub(pending.bytes)
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "pane input queue full",
            ));
        }
        let id = pending.next_id;
        pending.next_id = pending.next_id.wrapping_add(1);
        pending.last_enqueue = Some(Instant::now());
        if bytes == b"\r" || bytes == b"\n" {
            pending.last_enter = Some(id);
            pending.last_enter_ms = Some(crate::claude_compact::now_ms());
        }
        let (tx, rx) = mpsc::channel();
        pending.bytes += bytes.len();
        pending.messages += 1;
        pending.queue.push_back(Job {
            id,
            bytes,
            result: tx,
        });
        self.shared.ready.notify_one();
        Ok(Receipt {
            shared: Arc::downgrade(&self.shared),
            id,
            result: rx,
        })
    }

    pub(crate) fn last_enter(&self) -> Option<u64> {
        self.shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_enter
    }

    pub(crate) fn last_enter_ms(&self) -> Option<u64> {
        self.shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_enter_ms
    }
}

impl Clone for QueuedWriter {
    fn clone(&self) -> Self {
        self.shared.handles.fetch_add(1, Ordering::Relaxed);
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl Drop for QueuedWriter {
    fn drop(&mut self) {
        if self.shared.handles.fetch_sub(1, Ordering::AcqRel) == 1 {
            let mut pending = self
                .shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pending.closed = true;
            for job in pending.queue.drain(..) {
                let _ = job.result.send(Err(unavailable()));
            }
            self.shared.ready.notify_one();
            let active = pending.active.is_some();
            drop(pending);
            if active {
                self.shared.cancel(None);
            }
        }
    }
}

impl Write for QueuedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.submit(bytes.to_vec())?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Receipt {
    pub(crate) fn wait_timeout(self, timeout: Duration) -> io::Result<()> {
        match self.result.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(unavailable()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(shared) = self.shared.upgrade() {
                    let mut pending = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(index) = pending.queue.iter().position(|job| job.id == self.id) {
                        let job = pending.queue.remove(index).unwrap();
                        pending.bytes -= job.bytes.len();
                        pending.messages -= 1;
                    } else if pending.active == Some(self.id) {
                        // The write is uncertain: fail everything queued behind it, but keep
                        // the writer usable once the write returns or is cancelled.
                        pending.cancelling = Some(self.id);
                        let mut bytes = 0;
                        let mut messages = 0;
                        for job in pending.queue.drain(..) {
                            bytes += job.bytes.len();
                            messages += 1;
                            let _ = job.result.send(Err(unavailable()));
                        }
                        pending.bytes -= bytes;
                        pending.messages -= messages;
                        drop(pending);
                        shared.cancel(Some(self.id));
                    }
                }
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "pane input completion timed out",
                ))
            }
        }
    }
}

impl Shared {
    /// Cancel the worker's blocked write. `None` (last handle dropped) repeats until the
    /// worker exits; `Some(id)` repeats only while job `id` is still being cancelled.
    #[cfg(not(windows))]
    fn cancel(self: &Arc<Self>, _target: Option<u64>) {}

    #[cfg(windows)]
    fn cancel(self: &Arc<Self>, target: Option<u64>) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::IO::CancelSynchronousIo;
        let thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        let Some(thread) = thread.as_ref().and_then(|handle| handle.try_clone().ok()) else {
            return;
        };
        let shared = Arc::clone(self);
        // Repeat: cancellation can race the instant before WriteFile starts.
        let _ = std::thread::Builder::new()
            .name("pane-input-cancel".into())
            .spawn(move || {
                loop {
                    // Held across the cancel: the worker clears `cancelling` under this lock
                    // before it pops the next job, so only the target write can be cancelled.
                    let pending = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
                    if shared.exited.load(Ordering::Acquire)
                        || target.is_some_and(|id| pending.cancelling != Some(id))
                    {
                        break;
                    }
                    // SAFETY: this is an owned duplicate of exactly the pane writer thread handle.
                    unsafe {
                        CancelSynchronousIo(thread.as_raw_handle() as _);
                    }
                    drop(pending);
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BlockingWriter {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        output: Arc<Mutex<Vec<u8>>>,
        blocked: bool,
    }

    impl Write for BlockingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if !self.blocked {
                self.blocked = true;
                self.started.send(()).unwrap();
                self.release.recv().unwrap();
            }
            self.output.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    type Fixture = (
        QueuedWriter,
        mpsc::Receiver<()>,
        mpsc::Sender<()>,
        Arc<Mutex<Vec<u8>>>,
    );

    fn fixture() -> Fixture {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = QueuedWriter::new(Box::new(BlockingWriter {
            started: started_tx,
            release: release_rx,
            output: Arc::clone(&output),
            blocked: false,
        }))
        .unwrap();
        (writer, started_rx, release_tx, output)
    }

    #[test]
    fn fifo_and_flush_do_not_wait_for_the_writer() {
        let (mut writer, started, release, output) = fixture();
        let first = writer.submit(b"one".to_vec()).unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        writer.write_all(b"two").unwrap();
        writer.flush().unwrap();
        let last = writer.submit(b"three".to_vec()).unwrap();
        release.send(()).unwrap();
        first.wait_timeout(Duration::from_secs(1)).unwrap();
        last.wait_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(&*output.lock().unwrap(), b"onetwothree");
    }

    #[test]
    fn bounded_queue_and_expired_queued_input_are_explicit() {
        let (writer, started, release, output) = fixture();
        let first = writer.submit(b"first".to_vec()).unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        let expired = writer.submit(b"expired".to_vec()).unwrap();
        assert_eq!(
            expired
                .wait_timeout(Duration::from_millis(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        for _ in 1..MAX_MESSAGES {
            writer.submit(b"x".to_vec()).unwrap();
        }
        assert_eq!(
            writer.submit(b"overflow".to_vec()).err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        release.send(()).unwrap();
        first.wait_timeout(Duration::from_secs(1)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let barrier = loop {
            match writer.submit(b"end".to_vec()) {
                Ok(receipt) => break receipt,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::yield_now()
                }
                Err(error) => panic!("unexpected submission error: {error}"),
            }
        };
        barrier.wait_timeout(Duration::from_secs(1)).unwrap();
        let bytes = output.lock().unwrap();
        assert_eq!(bytes.len(), 5 + MAX_MESSAGES - 1 + 3);
        assert!(!bytes.windows(7).any(|window| window == b"expired"));
    }

    /// Blocks its first write until released, then fails it with `error`.
    struct FailingWriter {
        started: mpsc::Sender<()>,
        release: Option<mpsc::Receiver<()>>,
        error: Option<fn() -> io::Error>,
        output: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for FailingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if let Some(error) = self.error.take() {
                if let Some(release) = self.release.take() {
                    self.started.send(()).unwrap();
                    release.recv().unwrap();
                }
                return Err(error());
            }
            self.output.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn aborted() -> io::Error {
        #[cfg(windows)]
        {
            io::Error::from_raw_os_error(995)
        }
        #[cfg(not(windows))]
        {
            io::Error::other("write cancelled")
        }
    }

    #[test]
    fn active_timeout_fails_queued_input_but_keeps_the_writer_usable() {
        let (writer, started, release, output) = fixture();
        let active = writer.submit(b"first".to_vec()).unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        let queued = writer.submit(b"second".to_vec()).unwrap();
        assert_eq!(
            active
                .wait_timeout(Duration::from_millis(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(
            queued
                .wait_timeout(Duration::from_secs(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        let third = writer.submit(b"third".to_vec()).unwrap();
        release.send(()).unwrap();
        third.wait_timeout(Duration::from_secs(1)).unwrap();
        // Input queued behind the uncertain write is never delivered; later input is.
        assert_eq!(&*output.lock().unwrap(), b"firstthird");
        assert_eq!(writer.idle_activity().map(|(next, _)| next), Some(3));
    }

    #[test]
    fn dropping_the_last_handle_stops_the_worker_without_replay() {
        let (writer, started, release, output) = fixture();
        let _active = writer.submit(b"first".to_vec()).unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        let queued = writer.submit(b"second".to_vec()).unwrap();
        let exited = Arc::clone(&writer.shared.exited);
        drop(writer);
        assert_eq!(
            queued
                .wait_timeout(Duration::from_secs(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !exited.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(exited.load(Ordering::Acquire));
        // An in-flight write can complete after its handle is gone; queued writes cannot.
        assert_eq!(&*output.lock().unwrap(), b"first");
    }

    #[test]
    fn cancelled_write_error_does_not_close_the_queue() {
        let (started_tx, started) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = QueuedWriter::new(Box::new(FailingWriter {
            started: started_tx,
            release: Some(release_rx),
            error: Some(aborted),
            output: Arc::clone(&output),
        }))
        .unwrap();
        let active = writer.submit(b"first".to_vec()).unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(
            active
                .wait_timeout(Duration::from_millis(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        release.send(()).unwrap();
        // Wait until the worker has handled the cancelled write before submitting.
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while writer.idle_activity().is_none() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(writer.idle_activity().is_some());
        let later = writer.submit(b"later".to_vec()).unwrap();
        later.wait_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(&*output.lock().unwrap(), b"later");
        assert!(!writer.shared.exited.load(Ordering::Acquire));
    }

    #[test]
    fn uncancelled_write_error_still_closes_the_queue() {
        let (started_tx, _started) = mpsc::channel();
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = QueuedWriter::new(Box::new(FailingWriter {
            started: started_tx,
            release: None,
            error: Some(aborted),
            output: Arc::clone(&output),
        }))
        .unwrap();
        let first = writer.submit(b"first".to_vec()).unwrap();
        assert_eq!(
            first
                .wait_timeout(Duration::from_secs(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(
            writer.submit(b"next".to_vec()).err().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert!(output.lock().unwrap().is_empty());
    }
}
