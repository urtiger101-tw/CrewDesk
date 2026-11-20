//! Clipboard service and background work of the desktop host.
//!
//! Every system clipboard access runs on one FIFO worker thread. `set_text` and `get_text`
//! retry opening the clipboard while another process holds it (Win+V history, a remote
//! desktop client, a clipboard manager) and can block for seconds; the UI thread must never
//! wait for that. One queue keeps a copy ahead of a later paste, so copy-then-paste reads
//! the copied text. Results come back on `Host::clipboard_paths` and the worker wakes the
//! UI loop through [`Remote::wake`], as the path and agent paste workers do.
use super::*;
use std::collections::VecDeque;

/// Blocking clipboard access. Only the clipboard worker thread calls it.
pub(super) trait ClipboardIo {
    fn set_text(&mut self, text: &str) -> Result<(), String>;
    fn get_text(&mut self) -> Result<String, String>;
}

impl ClipboardIo for Clipboard {
    fn set_text(&mut self, text: &str) -> Result<(), String> {
        Clipboard::set_text(self, text)
    }
    fn get_text(&mut self) -> Result<String, String> {
        Clipboard::get_text(self)
    }
}

/// Opens the clipboard on the worker thread, so the handle never crosses threads. Called
/// again for the next job when opening failed. Tests inject a fake clipboard here.
pub(super) type ClipboardOpener =
    Arc<dyn Fn() -> Result<Box<dyn ClipboardIo>, String> + Send + Sync>;

/// Where the text of a clipboard read goes once the worker returns it.
#[derive(Clone, Debug)]
pub(super) enum TextSink {
    /// Paste into this pane, unless it is gone or belongs to another daemon by then.
    Pane(GridTarget),
    /// Insert into the open dialog's text field, if the dialog opened as this generation
    /// (`Host::dialog_generation`) is still open.
    Dialog(u64),
}

enum Job {
    Copy(String),
    Read(u64),
}

/// The host's handle to the clipboard worker thread.
pub(super) struct ClipboardWorker {
    opener: ClipboardOpener,
    /// Started on the first job; `None` again if the thread died, so the next job restarts it.
    jobs: Option<Sender<Job>>,
    next_id: u64,
    /// Reads queued on the worker, oldest first, with where their text goes.
    reads: VecDeque<(u64, TextSink)>,
    /// Reads found lost with a dead worker, until the host reports them (`take_lost`).
    lost: Vec<TextSink>,
}

impl ClipboardWorker {
    pub(super) fn new(opener: ClipboardOpener) -> Self {
        Self {
            opener,
            jobs: None,
            next_id: 0,
            reads: VecDeque::new(),
            lost: Vec::new(),
        }
    }

    /// The system clipboard. Tests use an in-memory one, so they never touch the desktop.
    pub(super) fn platform() -> Self {
        #[cfg(not(test))]
        let opener: ClipboardOpener =
            Arc::new(|| Clipboard::new().map(|c| Box::new(c) as Box<dyn ClipboardIo>));
        #[cfg(test)]
        let opener: ClipboardOpener = {
            let memory = Arc::new(Mutex::new(String::new()));
            Arc::new(move || Ok(Box::new(MemoryClipboard(memory.clone())) as Box<dyn ClipboardIo>))
        };
        Self::new(opener)
    }

    /// Reads still waiting for the worker.
    #[cfg(test)]
    pub(super) fn pending_reads(&self) -> usize {
        self.reads.len()
    }

    fn submit(
        &mut self,
        job: Job,
        results: &Sender<ClipboardResult>,
        remote: &Remote,
    ) -> Result<(), String> {
        let job = match &self.jobs {
            Some(jobs) => match jobs.send(job) {
                Ok(()) => return Ok(()),
                // The worker died (a panic in the platform clipboard); start a new one.
                Err(std::sync::mpsc::SendError(job)) => job,
            },
            None => job,
        };
        let (tx, rx) = channel();
        let opener = self.opener.clone();
        let results = results.clone();
        let remote = remote.clone();
        std::thread::Builder::new()
            .name("crewdesk-clipboard".into())
            .spawn(move || run_worker(&*opener, &rx, &results, &remote))
            .map_err(|error| error.to_string())?;
        tx.send(job).map_err(|error| error.to_string())?;
        self.jobs = Some(tx);
        Ok(())
    }

    /// Queue placing `text` on the clipboard.
    pub(super) fn copy(
        &mut self,
        text: String,
        results: &Sender<ClipboardResult>,
        remote: &Remote,
    ) -> Result<(), String> {
        self.submit(Job::Copy(text), results, remote)
    }

    /// Queue a text read behind every copy and read already queued.
    pub(super) fn read(
        &mut self,
        sink: TextSink,
        results: &Sender<ClipboardResult>,
        remote: &Remote,
    ) -> Result<(), String> {
        let id = self.next_id;
        self.next_id += 1;
        self.submit(Job::Read(id), results, remote)?;
        self.reads.push_back((id, sink));
        Ok(())
    }

    /// Where the text of read `id` goes. Reads finish in order, so older ones still queued
    /// were lost with a dead worker: they move to `take_lost`. An unknown id is stale.
    pub(super) fn finish(&mut self, id: u64) -> Option<TextSink> {
        while self.reads.front().is_some_and(|(queued, _)| *queued < id) {
            if let Some((_, sink)) = self.reads.pop_front() {
                self.lost.push(sink);
            }
        }
        match self.reads.front() {
            Some((queued, _)) if *queued == id => self.reads.pop_front().map(|(_, sink)| sink),
            _ => None,
        }
    }

    /// Reads that will never finish because their worker died, oldest first.
    pub(super) fn take_lost(&mut self) -> Vec<TextSink> {
        std::mem::take(&mut self.lost)
    }
}

fn run_worker(
    opener: &(dyn Fn() -> Result<Box<dyn ClipboardIo>, String> + Send + Sync),
    jobs: &Receiver<Job>,
    results: &Sender<ClipboardResult>,
    remote: &Remote,
) {
    let mut clipboard: Option<Box<dyn ClipboardIo>> = None;
    // Ends when the host drops its sender (the window closed).
    for job in jobs {
        let start = Instant::now();
        let (what, result) = match job {
            Job::Copy(text) => (
                "clipboard set_text",
                ClipboardResult::Copied(
                    opened(&mut clipboard, opener).and_then(|c| c.set_text(&text)),
                ),
            ),
            Job::Read(id) => (
                "clipboard get_text",
                ClipboardResult::Text(
                    id,
                    opened(&mut clipboard, opener).and_then(|c| c.get_text()),
                ),
            ),
        };
        log_slow(what, start);
        if results.send(result).is_err() {
            return;
        }
        remote.wake();
    }
}

/// The worker's clipboard, opened on first use and again after a failed open.
fn opened<'a>(
    clipboard: &'a mut Option<Box<dyn ClipboardIo>>,
    opener: &(dyn Fn() -> Result<Box<dyn ClipboardIo>, String> + Send + Sync),
) -> Result<&'a mut (dyn ClipboardIo + 'static), String> {
    if clipboard.is_none() {
        *clipboard = Some(opener()?);
    }
    clipboard
        .as_deref_mut()
        .ok_or_else(|| "unavailable".to_owned())
}

/// The clipboard `ClipboardWorker::platform` opens under test.
#[cfg(test)]
pub(super) struct MemoryClipboard(pub(super) Arc<Mutex<String>>);

#[cfg(test)]
impl ClipboardIo for MemoryClipboard {
    fn set_text(&mut self, text: &str) -> Result<(), String> {
        *self.0.lock().unwrap() = text.to_owned();
        Ok(())
    }
    fn get_text(&mut self) -> Result<String, String> {
        Ok(self.0.lock().unwrap().clone())
    }
}

impl Host {
    // ── Clipboard and background work ───────────────────────────────────────────────

    /// A copy or paste is waiting to be dispatched. Cheap: callers check it first so the
    /// common event pays nothing for the clipboard.
    pub(super) fn clipboard_requested(&self) -> bool {
        self.app.copy_request.is_some() || self.app.paste_request.is_some()
    }

    /// Dispatch the pending copy and paste to background workers; never blocks.
    pub(super) fn serve_clipboard(&mut self) {
        if let Some(text) = self.app.copy_request.take()
            && let Err(error) = self
                .clipboard
                .copy(text, &self.clipboard_paths.0, &self.remote)
        {
            self.app.local_notice = Some(format!("clipboard: {error}"));
        }
        match self.app.paste_request.take() {
            Some(PasteRequest::Text(target)) => {
                let queued = self.clipboard.read(
                    TextSink::Pane(target),
                    &self.clipboard_paths.0,
                    &self.remote,
                );
                match queued {
                    // The text arrives as a Paste from `clipboard_text_ready`; text committed
                    // while the worker is busy is typing, not clipboard text.
                    Ok(()) => self.app.paste_queued(),
                    Err(error) => {
                        self.app.paste_finished(false);
                        self.app.local_notice = Some(format!("clipboard: {error}"));
                    }
                }
            }
            Some(PasteRequest::Agent(target, kind)) => {
                let tx = self.clipboard_paths.0.clone();
                let remote = self.remote.clone();
                let spawned = std::thread::Builder::new()
                    .name("crewdesk-clipboard-agent".into())
                    .spawn(move || {
                        let result = crate::desktop_backend::clipboard_agent(&target);
                        let _ = tx.send(ClipboardResult::Agent(target, kind, result));
                        remote.wake();
                    });
                if let Err(error) = spawned {
                    self.app.local_notice = Some(format!("clipboard: {error}"));
                }
            }
            Some(PasteRequest::Paths(target, notice)) => self.read_clipboard_paths(target, notice),
            None => {}
        }
    }

    /// Ctrl+V in a dialog field: read off the UI thread, insert when the text arrives.
    pub(super) fn paste_into_dialog(&mut self) {
        let sink = TextSink::Dialog(self.dialog_generation);
        if let Err(error) = self
            .clipboard
            .read(sink, &self.clipboard_paths.0, &self.remote)
        {
            self.app.local_notice = Some(format!("clipboard: {error}"));
        }
    }

    /// The worker finished read `id`: do what the synchronous paste used to do, unless the
    /// read is stale (its pane is gone, or another daemon now serves the window).
    pub(super) fn clipboard_text_ready(&mut self, id: u64, result: Result<String, String>) {
        if let Some(sink) = self.clipboard.finish(id) {
            self.deliver_clipboard_text(sink, result);
        }
        // A pane paste lost with a dead worker gets the verdict a failed read gets. After
        // the delivery above, whose successful send would clear the notice.
        if self
            .clipboard
            .take_lost()
            .iter()
            .any(|lost| matches!(lost, TextSink::Pane(_)))
        {
            self.app.paste_finished(false);
        }
    }

    fn deliver_clipboard_text(&mut self, sink: TextSink, result: Result<String, String>) {
        let text = result.ok().filter(|text| !text.is_empty());
        match sink {
            TextSink::Pane(target) => {
                if !self.app.target_live(&target) {
                    self.app.paste_cancelled();
                    return;
                }
                let pasted = text.is_some();
                if let Some(text) = text {
                    self.app.send(GuiAction::Paste { target, text });
                    self.app.wake_caret();
                }
                self.app.paste_finished(pasted);
            }
            TextSink::Dialog(generation) => {
                if self.dialog == Dialog::None || self.dialog_generation != generation {
                    return;
                }
                let Some(clip) = text else { return };
                let machine = matches!(self.dialog, Dialog::Machines(_));
                if let Some(field) = lan::editable_field(&mut self.dialog) {
                    let line = if machine {
                        field.machine_paste(&clip)
                    } else {
                        clip.lines().next().unwrap_or_default().to_owned()
                    };
                    insert(field, &line);
                }
            }
        }
    }

    pub(super) fn read_clipboard_paths(&mut self, target: GridTarget, notice: String) {
        let tx = self.clipboard_paths.0.clone();
        let remote = self.remote.clone();
        let read = self.clipboard_reader;
        let spawned = std::thread::Builder::new()
            .name("crewdesk-clipboard-paths".into())
            .spawn(move || {
                let start = Instant::now();
                let result = read();
                log_slow("clipboard read_paths", start);
                let _ = tx.send(ClipboardResult::Paths(target, notice, result));
                remote.wake();
            });
        if let Err(error) = spawned {
            self.app.local_notice = Some(format!("clipboard: {error}"));
        }
    }
}
