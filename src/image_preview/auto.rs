//! Automatic image previews: an image link (an http(s) URL or a local `.png`/`.jpg`/`.jpeg`
//! path) that appears on a pane's screen is shown in that pane's image card, as if an agent had
//! run `image show`.
//!
//! Flow:
//! 1. [`scan`] runs on every pass of the hub housekeeping loop, under the state lock it already
//!    holds. A pane is due when its output has been quiet for [`QUIET`] and its `last_output`
//!    differs from the mark of its previous scan (the same generation trick as
//!    `Pane::prompt_hint`), so each burst of output is scanned at most once and the pane reader
//!    thread needs no change. The scan copies the visible screen text (wrapped rows joined) and
//!    queues one [`ScanJob`]; nothing else happens under the lock.
//! 2. A worker thread (at most [`WORKERS`], started on the first job) finds the links, applies
//!    the `image-links` mode, picks at most [`MAX_NEW_PER_SCAN`] links this pane has not handled
//!    yet (lowest on the screen first), downloads or reads them, re-encodes them and stores the
//!    result with [`super::store::store_validated`].
//!
//! A failure is one log line; nothing is ever written into the pane.
use super::{
    ImageLink, MAX_FILE_BYTES, MAX_PREVIEW_DIMENSION, PreparedPreview, clean_title, default_title,
    fetch_image, find_image_links, prepare_preview_bytes, prepare_preview_capped, resolve_local,
    validate_image_payload,
};
use crate::api::pane_id_str;
use crate::server::{PaneParser, Shared, State};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

/// Output must have been quiet this long before a pane's screen is scanned.
pub const QUIET: Duration = Duration::from_millis(400);
/// New links taken from one scan of one pane.
pub const MAX_NEW_PER_SCAN: usize = 2;
/// Links examined per scan, counted from the bottom of the screen. Bounds the file system
/// checks one scan can cause (`cat` of a file listing hundreds of images).
pub const MAX_CANDIDATES_PER_SCAN: usize = 32;
/// Links remembered per pane; the oldest is forgotten first.
pub const HANDLED_PER_PANE: usize = 64;
/// Scan jobs waiting for a worker; a job arriving when the queue is full is dropped.
pub const QUEUE_CAPACITY: usize = 8;
/// Worker threads, started on the first job.
pub const WORKERS: usize = 2;
/// Most bytes of screen text handed to the link finder (the bottom of the screen is kept).
const MAX_SCREEN_TEXT: usize = 512 * 1024;

/// `image-links` config value.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ImageLinks {
    /// URLs and local paths.
    #[default]
    All,
    /// Local paths only: this feature never makes a network request.
    Local,
    Off,
}

impl ImageLinks {
    pub const fn as_str(self) -> &'static str {
        match self {
            ImageLinks::All => "all",
            ImageLinks::Local => "local",
            ImageLinks::Off => "off",
        }
    }

    /// Whether this mode shows `link`.
    pub fn allows(self, link: &ImageLink) -> bool {
        match self {
            ImageLinks::All => true,
            ImageLinks::Local => matches!(link, ImageLink::Path(_)),
            ImageLinks::Off => false,
        }
    }
}

impl std::str::FromStr for ImageLinks {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Ok(ImageLinks::All),
            "local" => Ok(ImageLinks::Local),
            "off" => Ok(ImageLinks::Off),
            other => Err(format!("image-links: expected all|local|off, got {other}")),
        }
    }
}

impl std::fmt::Display for ImageLinks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What makes a link "the same" for the handled set. A file is identified by its content
/// version too, so a regenerated file (same path, new length or modified time) is new.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Identity {
    Url(String),
    File {
        path: PathBuf,
        len: u64,
        modified: Option<SystemTime>,
    },
}

/// Where a selected preview comes from, with its card title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Url {
        url: String,
        title: Option<String>,
    },
    File {
        path: PathBuf,
        title: Option<String>,
    },
}

impl Source {
    /// Key of the in-flight map: the same URL or file is prepared once at a time.
    fn key(&self) -> String {
        match self {
            Source::Url { url, .. } => format!("url:{url}"),
            Source::File { path, .. } => format!("file:{}", path.display()),
        }
    }

    /// For log lines: a URL without its query or fragment (they may carry tokens).
    fn describe(&self) -> String {
        match self {
            Source::Url { url, .. } => url.split(['?', '#']).next().unwrap_or(url).to_string(),
            Source::File { path, .. } => path.display().to_string(),
        }
    }
}

/// Bounded set of the links one pane has handled, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Handled {
    items: VecDeque<Identity>,
}

impl Handled {
    /// True when `id` was not handled yet; it is remembered from now on. At most
    /// [`HANDLED_PER_PANE`] identities are kept: the oldest is evicted.
    pub(crate) fn claim(&mut self, id: &Identity) -> bool {
        if self.items.contains(id) {
            return false;
        }
        if self.items.len() >= HANDLED_PER_PANE {
            self.items.pop_front();
        }
        self.items.push_back(id.clone());
        true
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
}

/// Worker-side memory, behind its own mutex so selection never needs the hub state lock.
/// Lock order: the hub state lock may be held when this is taken, never the reverse.
#[derive(Default)]
struct Memory {
    handled: HashMap<usize, Handled>,
    /// Source key -> panes waiting for the preparation already running for it.
    inflight: HashMap<String, Vec<usize>>,
}

/// The pieces of the pipeline that touch text, paths, files or the network; injected in tests.
pub(crate) struct Deps {
    pub find: fn(&str) -> Vec<ImageLink>,
    pub resolve: fn(&str, Option<&Path>) -> Option<PathBuf>,
    #[allow(clippy::type_complexity)]
    pub load: Box<dyn Fn(&Source) -> Result<PreparedPreview, String> + Send + Sync>,
}

impl Deps {
    fn real() -> Deps {
        Deps {
            find: find_image_links,
            resolve: resolve_local,
            load: Box::new(load_source),
        }
    }
}

/// Download or read `source` and re-encode it at the same edge the manual `image show` uses.
fn load_source(source: &Source) -> Result<PreparedPreview, String> {
    match source {
        Source::Url { url, title } => {
            let bytes = fetch_image(url)?;
            prepare_preview_bytes(url, &bytes, title.as_deref(), MAX_PREVIEW_DIMENSION)
        }
        Source::File { path, title } => {
            let meta = std::fs::metadata(path).map_err(|e| format!("cannot read file: {e}"))?;
            if !meta.is_file() {
                return Err("not a regular file".into());
            }
            if meta.len() > MAX_FILE_BYTES {
                return Err("file exceeds 32 MiB limit".into());
            }
            prepare_preview_capped(path, title.as_deref(), MAX_PREVIEW_DIMENSION)
        }
    }
}

/// One quiet pane's screen, waiting for a worker.
#[derive(Debug)]
pub(crate) struct ScanJob {
    pub pane: usize,
    pub text: String,
    pub cwd: Option<PathBuf>,
    pub mode: ImageLinks,
}

/// Hub-side state of the feature (`State::image_links`).
pub(crate) struct Auto {
    /// Pane -> `last_output` of its latest scan.
    marks: HashMap<usize, Instant>,
    memory: Arc<Mutex<Memory>>,
    queue: Option<SyncSender<ScanJob>>,
    deps: Arc<Deps>,
    workers: usize,
    /// The queue's receiving end when no worker owns it (`workers == 0`, tests only), so jobs
    /// stay queued instead of being refused.
    parked: Option<Arc<Mutex<Receiver<ScanJob>>>>,
    /// Jobs accepted by and dropped at the queue, for tests and diagnostics.
    pub(crate) submitted: u64,
    pub(crate) dropped: u64,
}

impl Default for Auto {
    fn default() -> Self {
        Auto::with(Deps::real(), WORKERS)
    }
}

fn lock_memory(memory: &Mutex<Memory>) -> MutexGuard<'_, Memory> {
    memory.lock().unwrap_or_else(|e| e.into_inner())
}

impl Auto {
    pub(crate) fn with(deps: Deps, workers: usize) -> Auto {
        Auto {
            marks: HashMap::new(),
            memory: Arc::default(),
            queue: None,
            deps: Arc::new(deps),
            workers,
            parked: None,
            submitted: 0,
            dropped: 0,
        }
    }

    /// Forget everything about a closed pane. A job already running for it stores nothing
    /// (the pane is gone) and clears what it remembered for it again.
    pub(crate) fn pane_removed(&mut self, pane: usize) {
        self.marks.remove(&pane);
        let mut memory = lock_memory(&self.memory);
        memory.handled.remove(&pane);
        for waiters in memory.inflight.values_mut() {
            waiters.retain(|p| *p != pane);
        }
    }

    /// Queue `job` without blocking; when the queue is full the job is dropped and logged.
    fn submit(&mut self, shared: &Shared, job: ScanJob) {
        let queue = match &self.queue {
            Some(queue) => queue.clone(),
            None => {
                let (queue, rx) = self.start_workers(shared);
                if self.workers == 0 {
                    self.parked = Some(rx);
                }
                self.queue = Some(queue.clone());
                queue
            }
        };
        let pane = job.pane;
        match queue.try_send(job) {
            Ok(()) => self.submitted += 1,
            Err(TrySendError::Full(_)) => {
                self.dropped += 1;
                crate::log!(
                    "image links {}: scan dropped, {QUEUE_CAPACITY} jobs already queued",
                    pane_id_str(pane)
                );
            }
            Err(TrySendError::Disconnected(_)) => {
                // Every worker is gone (none could start); try again on the next job.
                self.dropped += 1;
                self.queue = None;
                crate::log!("image links {}: no worker, scan dropped", pane_id_str(pane));
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn start_workers(
        &self,
        shared: &Shared,
    ) -> (SyncSender<ScanJob>, Arc<Mutex<Receiver<ScanJob>>>) {
        let (tx, rx) = mpsc::sync_channel(QUEUE_CAPACITY);
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..self.workers {
            let worker = Worker {
                // Weak: the queue sender lives in State, so a strong reference would keep the
                // state and these threads alive forever after the hub drops it.
                state: Arc::downgrade(shared),
                memory: self.memory.clone(),
                deps: self.deps.clone(),
            };
            let rx = rx.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("image-links-{n}"))
                .spawn(move || worker.run(&rx));
            if let Err(e) = spawned {
                crate::log!("image links: cannot start worker: {e}");
            }
        }
        (tx, rx)
    }
}

/// Scan every due pane: quiet for [`QUIET`] and not scanned since its last output. Called by
/// the housekeeping loop with the state lock held: O(1) when the feature is off or no local
/// desktop client shows previews, otherwise O(panes) plus one screen copy per due pane.
/// A pane skipped for lack of a client keeps its mark, so attaching a GUI later shows the links
/// that are on screen then.
pub(crate) fn scan(shared: &Shared, st: &mut State, now: Instant) {
    let mode = st.cfg.image_links;
    if mode == ImageLinks::Off || !st.desktop.wants_image_previews() {
        return;
    }
    let scrollback = st.cfg.scrollback;
    let mut jobs = Vec::new();
    for (&pane, p) in st.panes.iter_mut() {
        if now.saturating_duration_since(p.last_output) < QUIET
            || st.image_links.marks.get(&pane) == Some(&p.last_output)
        {
            continue;
        }
        st.image_links.marks.insert(pane, p.last_output);
        let Some(text) = p.vt(scrollback, screen_text) else {
            continue;
        };
        jobs.push(ScanJob {
            pane,
            text,
            cwd: p.cwd.as_ref().map(PathBuf::from),
            mode,
        });
    }
    for job in jobs {
        st.image_links.submit(shared, job);
    }
}

/// The live visible screen (normal or alternate, whichever is shown) as text, one line per
/// logical line: a row the terminal soft-wrapped is joined to the next one, so a URL that
/// wraps stays one token. A row whose last column is occupied is joined too, because ConPTY
/// repaints wrapped lines with cursor moves, which loses the wrap flag. An active scrollback
/// offset is ignored and restored. Never reads scrollback.
pub(crate) fn screen_text(vt: &mut PaneParser) -> String {
    let saved = vt.screen().scrollback();
    if saved != 0 {
        vt.screen_mut().set_scrollback(0);
    }
    let screen = vt.screen();
    let (rows, cols) = screen.size();
    let mut text = String::new();
    for (row, line) in (0..rows).zip(screen.rows(0, cols)) {
        text.push_str(&line);
        let full = cols > 0
            && screen
                .cell(row, cols - 1)
                .is_some_and(|c| !c.contents().trim().is_empty());
        if !(screen.row_wrapped(row) || full) {
            text.push('\n');
        }
    }
    if saved != 0 {
        vt.screen_mut().set_scrollback(saved);
    }
    if text.len() > MAX_SCREEN_TEXT {
        let mut start = text.len() - MAX_SCREEN_TEXT;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        text.drain(..start);
    }
    text
}

/// Pick at most [`MAX_NEW_PER_SCAN`] links to show, lowest on the screen (latest) first,
/// among the bottom [`MAX_CANDIDATES_PER_SCAN`] links `mode` allows. `identify` returns
/// `None` for a link that cannot be shown now (a path that is not an existing regular file):
/// it is skipped without being remembered. `claim` returns true for an identity not handled
/// yet and remembers it, so a link is handled once whatever its outcome.
pub(crate) fn select(
    links: &[ImageLink],
    mode: ImageLinks,
    mut identify: impl FnMut(&ImageLink) -> Option<(Identity, Source)>,
    mut claim: impl FnMut(&Identity) -> bool,
) -> Vec<Source> {
    let mut picked = Vec::new();
    for link in links
        .iter()
        .rev()
        .filter(|link| mode.allows(link))
        .take(MAX_CANDIDATES_PER_SCAN)
    {
        if picked.len() >= MAX_NEW_PER_SCAN {
            break;
        }
        let Some((identity, source)) = identify(link) else {
            continue;
        };
        if claim(&identity) {
            picked.push(source);
        }
    }
    picked
}

/// Card title for a URL: the last segment of its path, as `image show` uses the file name.
pub(crate) fn url_title(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.split(['?', '#']).next()?;
    let (_, path) = path.split_once('/')?;
    clean_title(path.rsplit('/').next()?)
}

/// A path that would reach another machine (`\\server\share`, `//server`, device paths).
/// Opening one can make Windows authenticate to that host, so it is never touched.
fn remote_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    if text.starts_with("\\\\") || text.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if let Some(Component::Prefix(prefix)) = path.components().next() {
            return !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_));
        }
    }
    false
}

/// The identity and source of `link` for a pane started in `cwd`. Reads file metadata for
/// paths (never under the state lock).
fn identify(link: &ImageLink, cwd: Option<&Path>, deps: &Deps) -> Option<(Identity, Source)> {
    match link {
        ImageLink::Url(url) => Some((
            Identity::Url(url.clone()),
            Source::Url {
                url: url.clone(),
                title: url_title(url),
            },
        )),
        ImageLink::Path(raw) => {
            let path = (deps.resolve)(raw, cwd)?;
            if remote_path(&path) {
                return None;
            }
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() {
                return None;
            }
            let title = default_title(&path);
            Some((
                Identity::File {
                    path: path.clone(),
                    len: meta.len(),
                    modified: meta.modified().ok(),
                },
                Source::File { path, title },
            ))
        }
    }
}

/// One worker thread's handles. Owns no strong reference to the hub state.
struct Worker {
    state: Weak<Mutex<State>>,
    memory: Arc<Mutex<Memory>>,
    deps: Arc<Deps>,
}

impl Worker {
    /// Take jobs until the hub state (and with it the queue sender) is dropped. Detached: the
    /// hub exits with `std::process::exit`, which never waits for this thread.
    fn run(&self, rx: &Mutex<Receiver<ScanJob>>) {
        loop {
            let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
            let Ok(job) = job else {
                return;
            };
            let pane = job.pane;
            let ran = crate::crash::catch_handled(std::panic::AssertUnwindSafe(|| self.scan(job)));
            if ran.is_err() {
                crate::log!(
                    "image links {}: scan panicked; contained",
                    pane_id_str(pane)
                );
            }
        }
    }

    /// Find, select and show the links of one scanned screen.
    fn scan(&self, job: ScanJob) {
        let links = (self.deps.find)(&job.text);
        if links.is_empty() {
            return;
        }
        let cwd = job.cwd.as_deref();
        let picked = select(
            &links,
            job.mode,
            |link| identify(link, cwd, &self.deps),
            |id| {
                lock_memory(&self.memory)
                    .handled
                    .entry(job.pane)
                    .or_default()
                    .claim(id)
            },
        );
        for source in picked {
            self.show(job.pane, source);
        }
    }

    /// Prepare `source` (once, even when several panes want it at the same time) and store it
    /// for `pane` and every pane that asked meanwhile.
    fn show(&self, pane: usize, source: Source) {
        let key = source.key();
        {
            let mut memory = lock_memory(&self.memory);
            if let Some(waiters) = memory.inflight.get_mut(&key) {
                if !waiters.contains(&pane) {
                    waiters.push(pane);
                }
                return;
            }
            memory.inflight.insert(key.clone(), vec![pane]);
        }
        let result = if matches!(source, Source::Url { .. }) && self.mode() != ImageLinks::All {
            Err("skipped: image-links no longer allows URLs".to_string())
        } else {
            crate::crash::catch_handled(std::panic::AssertUnwindSafe(|| (self.deps.load)(&source)))
                .unwrap_or_else(|_| Err("panicked while preparing".into()))
        };
        let panes = lock_memory(&self.memory)
            .inflight
            .remove(&key)
            .unwrap_or_default();
        let prepared = match result.and_then(|prepared| {
            validate_image_payload(
                &prepared.png,
                prepared.width,
                prepared.height,
                &prepared.sha256,
            )
            .map_err(|e| e.message)?;
            Ok(prepared)
        }) {
            Ok(prepared) => prepared,
            Err(error) => {
                crate::log!(
                    "image links {}: {}: {error}",
                    pane_id_str(pane),
                    source.describe()
                );
                return;
            }
        };
        for target in panes {
            self.store(target, &prepared);
        }
    }

    /// The current `image-links` mode, read at the moment of a network request so a config
    /// reload to `local` or `off` stops queued downloads. `Off` when the hub is gone.
    fn mode(&self) -> ImageLinks {
        match self.state.upgrade() {
            Some(state) => {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .cfg
                    .image_links
            }
            None => ImageLinks::Off,
        }
    }

    fn store(&self, pane: usize, prepared: &PreparedPreview) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        // Copied before the lock is taken: the PNG can be hundreds of KiB.
        let (key, png, sha256) = (
            prepared.key.clone(),
            prepared.png.clone(),
            prepared.sha256.clone(),
        );
        let stored = {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            if st.cfg.image_links == ImageLinks::Off {
                return;
            }
            super::store::store_validated(
                &mut st,
                pane,
                key,
                png,
                prepared.width,
                prepared.height,
                sha256,
            )
        };
        match stored {
            Ok(_) => {}
            Err(error) if error.code == "not_found" => {
                // Closed while the job ran; drop what was remembered for it after removal.
                let mut memory = lock_memory(&self.memory);
                memory.handled.remove(&pane);
            }
            Err(error) => crate::log!(
                "image links {}: not stored: {}",
                pane_id_str(pane),
                error.message
            ),
        }
    }
}

#[cfg(test)]
#[path = "auto_tests.rs"]
mod tests;
