//! Ordered ANSI output. Only the writer owns socket I/O; its queue lock never spans a write.
use super::{Client, State, render_client};
use crate::proto::{ServerMsg, write_msg};
use interprocess::local_socket::Stream;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_CONTROLS: usize = 16;
const MAX_CONTROL_BYTES: usize = 4 * 1024 * 1024;
const EXIT_GRACE: Duration = Duration::from_secs(2);

// Preview clients (debug-frame and test fixtures) have no connection or worker.
pub(crate) trait ClientSender: Send {
    fn outbox(&self) -> Option<&Outbox>;
}

impl ClientSender for io::Sink {
    fn outbox(&self) -> Option<&Outbox> {
        None
    }
}

impl ClientSender for Outbox {
    fn outbox(&self) -> Option<&Outbox> {
        Some(self)
    }
}

enum Item {
    Frame(String),
    Clipboard(String),
    Exit(String),
}

#[derive(Default)]
struct Queue {
    items: VecDeque<Item>,
    // Reservations include the item currently being written.
    frame: bool,
    controls: usize,
    control_bytes: usize,
    exiting: bool,
    closed: bool,
}

struct Writer {
    queue: Mutex<Queue>,
    ready: Condvar,
    disconnect: Box<dyn Fn() + Send + Sync>,
}

impl Writer {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn close(&self) {
        let mut q = self.lock();
        if q.closed {
            return;
        }
        q.closed = true;
        q.items.clear();
        drop(q);
        self.ready.notify_all();
        (self.disconnect)();
    }

    fn run(&self, mut send: impl FnMut(&ServerMsg) -> io::Result<()>) {
        loop {
            let mut q = self.lock();
            let item = loop {
                if q.closed {
                    return;
                }
                if let Some(item) = q.items.pop_front() {
                    break item;
                }
                q = self.ready.wait(q).unwrap_or_else(|e| e.into_inner());
            };
            drop(q);

            let (msg, control_len) = match item {
                Item::Frame(text) => (ServerMsg::Output(text), None),
                Item::Clipboard(text) => {
                    let len = text.len();
                    (ServerMsg::Output(text), Some(len))
                }
                Item::Exit(text) => {
                    let _ = send(&ServerMsg::Exit(text));
                    break;
                }
            };
            if send(&msg).is_err() {
                break;
            }
            let mut q = self.lock();
            if let Some(len) = control_len {
                q.controls -= 1;
                q.control_bytes -= len;
            } else {
                q.frame = false;
            }
        }
        self.close();
    }
}

pub(crate) struct Outbox(Arc<Writer>);

impl Outbox {
    pub(super) fn attach(stream: Arc<Stream>) -> io::Result<Self> {
        let socket = stream.clone();
        Self::start(
            move |msg| {
                write_msg(&mut &*socket, msg)?;
                // DisconnectNamedPipe discards unread bytes. Flush the final Exit on the
                // writer before disconnecting; the hub can still cancel an unresponsive peer.
                #[cfg(windows)]
                if matches!(msg, ServerMsg::Exit(_)) {
                    let Stream::NamedPipe(pipe) = &*socket;
                    pipe.inner().flush()?;
                }
                Ok(())
            },
            move || disconnect(&stream),
        )
    }

    fn start(
        send: impl FnMut(&ServerMsg) -> io::Result<()> + Send + 'static,
        disconnect: impl Fn() + Sync + Send + 'static,
    ) -> io::Result<Self> {
        let writer = Arc::new(Writer {
            queue: Mutex::default(),
            ready: Condvar::new(),
            disconnect: Box::new(disconnect),
        });
        let worker = writer.clone();
        std::thread::Builder::new()
            .name("ansi-writer".into())
            .spawn(move || worker.run(send))?;
        Ok(Self(writer))
    }

    fn push_frame(&self, text: String) {
        let mut q = self.0.lock();
        if !q.closed {
            // The hub lock serializes producers. Only the worker can release this slot.
            debug_assert!(!q.frame && !q.exiting);
            q.frame = true;
            q.items.push_back(Item::Frame(text));
            self.0.ready.notify_one();
        }
    }

    fn control(&self, bytes: usize, item: impl FnOnce() -> Item) {
        let mut q = self.0.lock();
        if q.closed || q.exiting {
            return;
        }
        if q.controls == MAX_CONTROLS || bytes > MAX_CONTROL_BYTES - q.control_bytes {
            drop(q);
            self.0.close();
            return;
        }
        let item = item();
        q.exiting = matches!(item, Item::Exit(_));
        q.controls += 1;
        q.control_bytes += bytes;
        q.items.push_back(item);
        self.0.ready.notify_one();
    }

    pub(super) fn clipboard(&self, seq: &str) {
        self.control(seq.len(), || Item::Clipboard(seq.to_owned()));
    }
}

impl Drop for Outbox {
    fn drop(&mut self) {
        if !self.0.lock().exiting {
            self.0.close();
        }
    }
}

// Detached clients leave the input map immediately. Keep cancellation available until
// their ordered Exit drains, even if their reader never resumes.
pub(super) struct Closing {
    writer: Arc<Writer>,
    deadline: Instant,
}

impl Closing {
    pub(super) fn pending(&self) -> bool {
        if Instant::now() >= self.deadline {
            self.writer.close();
        }
        !self.writer.lock().closed
    }

    fn drain(&self) {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        let (q, _) = self
            .writer
            .ready
            .wait_timeout_while(self.writer.lock(), remaining, |q| !q.closed)
            .unwrap_or_else(|e| e.into_inner());
        if !q.closed {
            drop(q);
            self.writer.close();
        }
    }
}

impl State {
    // An explicit daemon stop already freezes state through process exit (in particular,
    // no render tick may overwrite its final snapshot). Wait only for exits already queued,
    // with an absolute deadline per client. Ordinary session teardown never waits here.
    pub(super) fn finish_shutdown(&mut self) -> ! {
        crate::agent_session::stop_all(self);
        for exit in &self.closing_ansi {
            exit.drain();
        }
        std::process::exit(0)
    }

    pub(super) fn render_ansi_clients(&mut self) {
        let mut clients = std::mem::take(&mut self.clients);
        clients.retain(|_, client| {
            let Some(outbox) = client.sender.outbox() else {
                return true;
            };
            let q = outbox.0.lock();
            if q.closed {
                return false;
            }
            if q.frame {
                drop(q);
                client.frame.invalidate();
                return true;
            }
            drop(q);
            if let Some(text) = render_client(self, client)
                && !text.is_empty()
                && let Some(outbox) = client.sender.outbox()
            {
                outbox.push_frame(text);
            }
            true
        });
        self.clients = clients;
    }

    pub(super) fn exit_ansi_client(&mut self, client: Client, reason: String) {
        if let Some(outbox) = client.sender.outbox() {
            outbox.control(reason.len(), || Item::Exit(reason));
            self.closing_ansi.push(Closing {
                writer: outbox.0.clone(),
                deadline: Instant::now() + EXIT_GRACE,
            });
        }
    }
}

#[cfg(windows)]
fn disconnect(stream: &Stream) {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    let Stream::NamedPipe(pipe) = stream;
    let handle = pipe.as_handle().as_raw_handle();
    // SAFETY: this accepted pipe stays owned by the Arc throughout both calls.
    // Disconnect also prevents a new read or write racing just after cancellation.
    unsafe {
        windows_sys::Win32::System::IO::CancelIoEx(handle, std::ptr::null());
        windows_sys::Win32::System::Pipes::DisconnectNamedPipe(handle);
    }
}

#[cfg(unix)]
fn disconnect(stream: &Stream) {
    let Stream::UdSocket(socket) = stream;
    let _ = socket.inner().shutdown(std::net::Shutdown::Both);
}

#[cfg(test)]
mod tests;
