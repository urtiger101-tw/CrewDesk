//! Daemon store, validation, and CLI helpers for Sigma generated image preview floats.
use crate::api::{ApiError, ApiResult, Reply, lock, pane_id_str};
use crate::server::Shared;
pub use crewdesk_proto::image_preview::{
    ImagePreviewFrame, ImagePreviewView, MAX_PNG_BYTES, MAX_PREVIEW_DIMENSION, MAX_PREVIEWS,
    MIN_FRAME_BYTES, Snapshot,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_RAW_DIMENSION: u32 = 8192;
/// Largest edge the CLI tries first. The effective edge is also bounded by the wire limit
/// `MAX_PREVIEW_DIMENSION`, so raising that proto constant is what unlocks sharper previews.
pub const PREFERRED_MAX_EDGE: u32 = 1600;
/// The longest edge a hub from before the 1600 px wire limit accepts. A hub that rejects a
/// preview's dimensions gets one retry at this edge (`send_preview`).
pub const LEGACY_MAX_EDGE: u32 = 1024;
/// Retry edges below the wire maximum (kept for callers of the original API).
pub const RETRY_DIMENSIONS: [u32; 2] = [768, 512];
/// Edges tried, in order, until the re-encoded PNG fits `MAX_PNG_BYTES`.
pub const CANDIDATE_EDGES: [u32; 5] = [PREFERRED_MAX_EDGE, 1280, 1024, 768, 512];
/// Longest title kept in the PNG metadata (characters).
pub const MAX_TITLE_CHARS: usize = 120;
const TITLE_KEYWORD: &str = "Title";
pub const MAX_PREVIEWS_PER_PANE: usize = 4;
pub const MAX_TOTAL_STORE_BYTES: usize = 16 * 1024 * 1024;

/// One preview stored in daemon memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPreview {
    pub pane: usize,
    pub id: u64,
    pub key: String,
    pub revision: u64,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub png: Vec<u8>,
}

pub fn is_canonical_hex_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Default)]
pub struct Store {
    previews: Vec<StoredPreview>,
    revision: u64,
    next_id: u64,
}

impl Store {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.previews.len()
    }

    pub fn is_empty(&self) -> bool {
        self.previews.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.previews.iter().map(|p| p.png.len()).sum()
    }

    pub fn upsert(
        &mut self,
        pane: usize,
        key: String,
        png: Vec<u8>,
        width: u32,
        height: u32,
        sha256: String,
    ) -> Result<(u64, u64), ApiError> {
        if !is_canonical_hex_key(&key) {
            return Err(ApiError::new(
                "invalid_argument",
                "key must be 64 lowercase hex characters",
            ));
        }
        let png_len = png.len();
        if png_len > MAX_TOTAL_STORE_BYTES {
            return Err(ApiError::new(
                "limit_exceeded",
                "preview exceeds total store capacity",
            ));
        }
        if let Some(pos) = self
            .previews
            .iter()
            .position(|p| p.pane == pane && p.key == key)
        {
            let existing = &self.previews[pos];
            let id = existing.id;
            let revision = existing.revision.saturating_add(1);
            let prev_len = existing.png.len();
            while self.total_bytes() - prev_len + png_len > MAX_TOTAL_STORE_BYTES
                && !self.previews.is_empty()
            {
                let victim = self.previews.iter().position(|p| p.id != id).unwrap_or(0);
                self.previews.remove(victim);
            }
            if let Some(idx) = self.previews.iter().position(|p| p.id == id) {
                self.previews[idx] = StoredPreview {
                    pane,
                    id,
                    key,
                    revision,
                    width,
                    height,
                    sha256,
                    png,
                };
            } else {
                self.previews.push(StoredPreview {
                    pane,
                    id,
                    key,
                    revision,
                    width,
                    height,
                    sha256,
                    png,
                });
            }
            self.revision = self.revision.saturating_add(1);
            return Ok((id, revision));
        }

        let pane_count = self.previews.iter().filter(|p| p.pane == pane).count();
        if pane_count >= MAX_PREVIEWS_PER_PANE
            && let Some(oldest) = self.previews.iter().position(|p| p.pane == pane)
        {
            self.previews.remove(oldest);
        }
        while self.previews.len() >= MAX_PREVIEWS && !self.previews.is_empty() {
            self.previews.remove(0);
        }
        while self.total_bytes() + png_len > MAX_TOTAL_STORE_BYTES && !self.previews.is_empty() {
            self.previews.remove(0);
        }

        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        let revision = 1;
        self.previews.push(StoredPreview {
            pane,
            id,
            key,
            revision,
            width,
            height,
            sha256,
            png,
        });
        self.revision = self.revision.saturating_add(1);
        Ok((id, revision))
    }

    pub fn pane_removed(&mut self, pid: usize) {
        let prev_len = self.previews.len();
        self.previews.retain(|p| p.pane != pid);
        if self.previews.len() != prev_len {
            self.revision = self.revision.saturating_add(1);
        }
    }

    pub fn snapshot(&self, epoch: &str, _frame_bytes: usize) -> Snapshot {
        let previews = self
            .previews
            .iter()
            .map(|p| crewdesk_proto::image_preview::ImagePreviewView {
                pane_id: p.pane as u64,
                id: p.id,
                revision: p.revision,
                width: p.width,
                height: p.height,
                sha256: p.sha256.clone(),
                png: p.png.clone(),
            })
            .collect();
        Snapshot {
            daemon_epoch: epoch.to_string(),
            revision: self.revision,
            previews,
        }
    }
}

pub fn validate_image_payload(
    png: &[u8],
    width: u32,
    height: u32,
    sha256: &str,
) -> Result<(), ApiError> {
    if png.is_empty() || png.len() > MAX_PNG_BYTES {
        return Err(ApiError::new("invalid_argument", "png size out of bounds"));
    }
    if width == 0 || width > MAX_PREVIEW_DIMENSION || height == 0 || height > MAX_PREVIEW_DIMENSION
    {
        return Err(ApiError::new(
            "invalid_argument",
            "dimensions out of bounds",
        ));
    }
    let computed_hash = format!("{:x}", Sha256::digest(png));
    if computed_hash != sha256 {
        return Err(ApiError::new("invalid_argument", "sha256 mismatch"));
    }
    if png.len() < 8 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(ApiError::new("invalid_argument", "not a valid png"));
    }
    let decoder = png::Decoder::new(Cursor::new(png));
    let reader = decoder
        .read_info()
        .map_err(|e| ApiError::new("invalid_argument", format!("invalid png header: {e}")))?;
    let info = reader.info();
    if info.width != width || info.height != height {
        return Err(ApiError::new(
            "invalid_argument",
            "header dimensions do not match request",
        ));
    }
    Ok(())
}

pub fn handle(
    shared: &Shared,
    pane: usize,
    key: String,
    png: Vec<u8>,
    width: u32,
    height: u32,
    sha256: String,
) -> ApiResult {
    validate_image_payload(&png, width, height, &sha256)?;
    let mut state = lock(shared);
    if !state.panes.contains_key(&pane) {
        return Err(ApiError::new(
            "not_found",
            format!("pane {} does not exist", pane_id_str(pane)),
        ));
    }
    let (id, revision) =
        state
            .image_previews
            .upsert(pane, key, png, width, height, sha256.clone())?;
    state.desktop.invalidate();
    Ok(Reply::Json(json!({
        "accepted": true,
        "pane": pane_id_str(pane),
        "id": id,
        "revision": revision,
        "width": width,
        "height": height,
        "sha256": sha256,
    })))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePreviewCliSpec {
    pub pane: usize,
    pub file_path: PathBuf,
}

pub fn parse_cli(args: &[String], current: Option<usize>) -> Result<ImagePreviewCliSpec, String> {
    let mut pane_opt = None;
    let mut file_opt = None;
    let mut i = 0;
    while i < args.len() {
        let (key, inline) = args[i]
            .split_once('=')
            .map_or((args[i].as_str(), None), |(k, v)| (k, Some(v)));
        i += 1;
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args
                    .get(i)
                    .ok_or_else(|| format!("missing value for {key}"))?;
                i += 1;
                v.as_str()
            }
        };
        match key {
            "--pane" => {
                if pane_opt.is_some() {
                    return Err("duplicate option: --pane".into());
                }
                let pid = crate::api::parse_pane_id(value)
                    .ok_or_else(|| "--pane must be a pane ID such as p1".to_string())?;
                pane_opt = Some(pid);
            }
            "--file" => {
                if file_opt.is_some() {
                    return Err("duplicate option: --file".into());
                }
                file_opt = Some(PathBuf::from(value));
            }
            _ => return Err(format!("unknown option: {key}")),
        }
    }

    let file_path = file_opt.ok_or_else(|| "--file is required".to_string())?;
    if !file_path.is_absolute() {
        return Err("path must be absolute".into());
    }
    let is_png = file_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    if !is_png {
        return Err("file must be a .png".into());
    }
    let meta = std::fs::metadata(&file_path)
        .map_err(|e| format!("cannot read file {}: {e}", file_path.display()))?;
    if !meta.is_file() {
        return Err("file must be a regular file".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err("file exceeds 32 MiB limit".into());
    }

    let current_pane = current
        .ok_or_else(|| "run from the source pane; CREWDESK_PANE_ID is not set".to_string())?;
    if let Some(target_pane) = pane_opt
        && target_pane != current_pane
    {
        return Err("run from the source pane; --pane must equal CREWDESK_PANE_ID".into());
    }
    Ok(ImagePreviewCliSpec {
        pane: current_pane,
        file_path,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedPreview {
    pub key: String,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
}

pub fn decode_to_rgba8(png_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if png_bytes.len() < 8 || &png_bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("file does not have a valid PNG signature".into());
    }
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 {
        return Err("image dimensions must be non-zero".into());
    }
    if width > MAX_RAW_DIMENSION || height > MAX_RAW_DIMENSION {
        return Err(format!(
            "image dimensions {width}x{height} exceed {MAX_RAW_DIMENSION} limit"
        ));
    }
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "cannot calculate buffer size".to_string())?;
    let mut raw_buf = vec![0u8; buf_size];
    let frame_info = reader.next_frame(&mut raw_buf).map_err(|e| e.to_string())?;
    let raw = &raw_buf[..frame_info.buffer_size()];
    let rgba = match frame_info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for chunk in raw.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for &g in raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for chunk in raw.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        _ => return Err("unsupported color type after expansion".into()),
    };
    Ok((width, height, rgba))
}

pub fn box_downscale_rgba8(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h {
        return src.to_vec();
    }
    let mut dst = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    for dy in 0..dst_h {
        let sy_start = (dy as u64 * src_h as u64 / dst_h as u64) as u32;
        let sy_end =
            (((dy + 1) as u64 * src_h as u64).div_ceil(dst_h as u64)).min(src_h as u64) as u32;
        for dx in 0..dst_w {
            let sx_start = (dx as u64 * src_w as u64 / dst_w as u64) as u32;
            let sx_end =
                (((dx + 1) as u64 * src_w as u64).div_ceil(dst_w as u64)).min(src_w as u64) as u32;

            let mut r_sum = 0u64;
            let mut g_sum = 0u64;
            let mut b_sum = 0u64;
            let mut a_sum = 0u64;
            let mut count = 0u64;

            for sy in sy_start..sy_end {
                for sx in sx_start..sx_end {
                    let idx = ((sy * src_w + sx) * 4) as usize;
                    r_sum += src[idx] as u64;
                    g_sum += src[idx + 1] as u64;
                    b_sum += src[idx + 2] as u64;
                    a_sum += src[idx + 3] as u64;
                    count += 1;
                }
            }
            if count == 0 {
                let idx = ((sy_start * src_w + sx_start) * 4) as usize;
                r_sum = src[idx] as u64;
                g_sum = src[idx + 1] as u64;
                b_sum = src[idx + 2] as u64;
                a_sum = src[idx + 3] as u64;
                count = 1;
            }
            let out_idx = ((dy * dst_w + dx) * 4) as usize;
            dst[out_idx] = (r_sum / count) as u8;
            dst[out_idx + 1] = (g_sum / count) as u8;
            dst[out_idx + 2] = (b_sum / count) as u8;
            dst[out_idx + 3] = (a_sum / count) as u8;
        }
    }
    dst
}

pub fn encode_rgba8_to_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    encode_rgba8_to_png_titled(w, h, rgba, None)
}

/// Clamp a user supplied title: trim, drop control characters, cap at `MAX_TITLE_CHARS`.
pub fn clean_title(title: &str) -> Option<String> {
    let cleaned: String = title
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    let cleaned = cleaned.trim().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Like `encode_rgba8_to_png`, and stores `title` in an iTXt `Title` chunk. The chunk is
/// ancillary, so older readers ignore it and the wire format does not change.
pub fn encode_rgba8_to_png_titled(
    w: u32,
    h: u32,
    rgba: &[u8],
    title: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        if let Some(title) = title.and_then(clean_title) {
            encoder
                .add_itxt_chunk(TITLE_KEYWORD.to_string(), title)
                .map_err(|e| e.to_string())?;
        }
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Balanced);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// The title stored by `encode_rgba8_to_png_titled`, if any. Only metadata chunks before the
/// image data are read.
pub fn png_title(png_bytes: &[u8]) -> Option<String> {
    let reader = png::Decoder::new(Cursor::new(png_bytes)).read_info().ok()?;
    reader
        .info()
        .utf8_text
        .iter()
        .find(|chunk| chunk.keyword == TITLE_KEYWORD)
        .and_then(|chunk| chunk.get_text().ok())
        .and_then(|text| clean_title(&text))
}

static TITLES: std::sync::Mutex<std::collections::BTreeMap<(u64, u64), String>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
const MAX_NOTED_TITLES: usize = 256;

/// GUI side: remember the title embedded in the PNG of preview `(pane, id)`. Call it where a
/// preview arrives from the hub; `title_of` then feeds the card header. Bounded, newest wins.
pub fn note_png_title(pane: u64, id: u64, png_bytes: &[u8]) {
    let mut titles = TITLES.lock().unwrap_or_else(|e| e.into_inner());
    match png_title(png_bytes) {
        Some(title) => {
            if titles.len() >= MAX_NOTED_TITLES && !titles.contains_key(&(pane, id)) {
                titles.pop_first();
            }
            titles.insert((pane, id), title);
        }
        None => {
            titles.remove(&(pane, id));
        }
    }
}

/// The title noted for preview `(pane, id)`, if any.
pub fn title_of(pane: u64, id: u64) -> Option<String> {
    TITLES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(pane, id))
        .cloned()
}

fn scale_dimensions(w: u32, h: u32, max_edge: u32) -> (u32, u32) {
    let long_edge = w.max(h);
    if long_edge <= max_edge {
        return (w, h);
    }
    let factor = max_edge as f64 / long_edge as f64;
    let target_w = (w as f64 * factor).round().max(1.0) as u32;
    let target_h = (h as f64 * factor).round().max(1.0) as u32;
    (target_w, target_h)
}

pub fn prepare_preview(path: &Path) -> Result<PreparedPreview, String> {
    prepare_preview_titled(path, None)
}

/// Decode the PNG at `path`, downscale it until it fits the wire limits and re-encode it,
/// embedding `title` as metadata.
pub fn prepare_preview_titled(path: &Path, title: Option<&str>) -> Result<PreparedPreview, String> {
    prepare_preview_capped(path, title, MAX_PREVIEW_DIMENSION)
}

/// `prepare_preview_titled` with no edge longer than `max_edge` (and the wire limit).
pub fn prepare_preview_capped(
    path: &Path,
    title: Option<&str>,
    max_edge: u32,
) -> Result<PreparedPreview, String> {
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("cannot canonicalize {}: {e}", path.display()))?;
    let key = format!(
        "{:x}",
        Sha256::digest(canonical.to_string_lossy().as_bytes())
    );

    let mut file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("file exceeds 32 MiB limit".into());
    }

    let (src_w, src_h, rgba) = decode_to_rgba8(&bytes)?;
    let mut tried = Vec::new();
    for edge in CANDIDATE_EDGES {
        let edge = edge.min(MAX_PREVIEW_DIMENSION).min(max_edge);
        let (dst_w, dst_h) = scale_dimensions(src_w, src_h, edge);
        if tried.contains(&(dst_w, dst_h)) {
            continue;
        }
        tried.push((dst_w, dst_h));
        let scaled_rgba = box_downscale_rgba8(&rgba, src_w, src_h, dst_w, dst_h);
        let encoded = encode_rgba8_to_png_titled(dst_w, dst_h, &scaled_rgba, title)?;
        if encoded.len() <= MAX_PNG_BYTES {
            let sha256 = format!("{:x}", Sha256::digest(&encoded));
            return Ok(PreparedPreview {
                key,
                png: encoded,
                width: dst_w,
                height: dst_h,
                sha256,
            });
        }
    }
    Err(format!(
        "encoded image exceeds {} KiB limit after downscaling",
        MAX_PNG_BYTES / 1024
    ))
}

/// A preview the hub accepted: the sent size and the hub's reply.
#[derive(Debug)]
pub struct SentPreview {
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub reply: serde_json::Value,
}

/// Why `send_preview` failed: the file could not be prepared, or the hub refused it.
#[derive(Debug)]
pub enum SendPreviewError {
    Prepare(String),
    Hub(ApiError),
}

impl From<SendPreviewError> for anyhow::Error {
    fn from(error: SendPreviewError) -> Self {
        match error {
            SendPreviewError::Prepare(message) => anyhow::anyhow!(message),
            SendPreviewError::Hub(error) => error.into(),
        }
    }
}

/// An older hub (limited to `LEGACY_MAX_EDGE`) refused the preview for its size.
fn rejected_dimensions(error: &ApiError) -> bool {
    error.code == "invalid_argument" && error.message.contains("dimensions out of bounds")
}

/// Prepare `path` for `pane` and send it with `send`. If the hub rejects the dimensions
/// of a preview longer than `LEGACY_MAX_EDGE`, retry once at that edge.
pub fn send_preview(
    pane: usize,
    path: &Path,
    title: Option<&str>,
    mut send: impl FnMut(crate::api::Request) -> Result<serde_json::Value, ApiError>,
) -> Result<SentPreview, SendPreviewError> {
    let mut max_edge = MAX_PREVIEW_DIMENSION;
    loop {
        let prepared =
            prepare_preview_capped(path, title, max_edge).map_err(SendPreviewError::Prepare)?;
        let (width, height, bytes) = (prepared.width, prepared.height, prepared.png.len());
        let request = crate::api::Request::ImagePreview {
            pane,
            key: prepared.key,
            png: prepared.png,
            w: width,
            h: height,
            sha256: prepared.sha256,
        };
        match send(request) {
            Ok(reply) => {
                return Ok(SentPreview {
                    width,
                    height,
                    bytes,
                    reply,
                });
            }
            Err(error)
                if max_edge > LEGACY_MAX_EDGE
                    && width.max(height) > LEGACY_MAX_EDGE
                    && rejected_dimensions(&error) =>
            {
                max_edge = LEGACY_MAX_EDGE;
            }
            Err(error) => return Err(SendPreviewError::Hub(error)),
        }
    }
}

pub fn run_cli(args: &[String], current: Option<usize>) -> anyhow::Result<i32> {
    let spec = match parse_cli(args, current) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("crewdesk-hub integration: {err}");
            return Ok(2);
        }
    };
    match send_preview(spec.pane, &spec.file_path, None, crate::integrations::query) {
        Ok(sent) => {
            println!("{}", json!({ "result": sent.reply }));
            Ok(0)
        }
        Err(SendPreviewError::Prepare(err)) => {
            eprintln!("{}", json!({ "error": err }));
            Ok(1)
        }
        Err(SendPreviewError::Hub(error)) => {
            eprintln!("{}", json!({ "error": error }));
            Ok(1)
        }
    }
}

/// Parsed `crewdesk-hub image show` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageShowSpec {
    pub pane: usize,
    pub file_path: PathBuf,
    pub title: Option<String>,
}

fn split_option(arg: &str) -> (&str, Option<&str>) {
    arg.split_once('=')
        .map_or((arg, None), |(k, v)| (k, Some(v)))
}

/// Parse `image show PATH [--pane pN] [--title T]`. `current` is the pane from
/// `CREWDESK_PANE_ID`; it is the default target and a different `--pane` is rejected.
/// A relative PATH is resolved against `cwd`.
pub fn parse_show_cli(
    args: &[String],
    current: Option<usize>,
    cwd: Option<&Path>,
) -> Result<ImageShowSpec, String> {
    let mut pane_opt = None;
    let mut title_opt: Option<String> = None;
    let mut path_opt: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        i += 1;
        if !arg.starts_with("--") {
            if path_opt.is_some() {
                return Err(format!("unexpected extra argument: {arg}"));
            }
            path_opt = Some(PathBuf::from(arg));
            continue;
        }
        let (key, inline) = split_option(arg);
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args
                    .get(i)
                    .ok_or_else(|| format!("missing value for {key}"))?;
                i += 1;
                v.as_str()
            }
        };
        match key {
            "--pane" => {
                if pane_opt.is_some() {
                    return Err("duplicate option: --pane".into());
                }
                pane_opt = Some(
                    crate::api::parse_pane_id(value)
                        .ok_or_else(|| "--pane must be a pane ID such as p1".to_string())?,
                );
            }
            "--title" => {
                if title_opt.is_some() {
                    return Err("duplicate option: --title".into());
                }
                title_opt = Some(value.to_string());
            }
            _ => return Err(format!("unknown option: {key}")),
        }
    }
    let path =
        path_opt.ok_or_else(|| "usage: image show PATH [--pane pN] [--title T]".to_string())?;
    let file_path = if path.is_absolute() {
        path
    } else {
        cwd.ok_or_else(|| "cannot resolve a relative path without a working directory".to_string())?
            .join(path)
    };
    let meta = std::fs::metadata(&file_path)
        .map_err(|e| format!("cannot read file {}: {e}", file_path.display()))?;
    if !meta.is_file() {
        return Err("path must be a regular file".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err("file exceeds 32 MiB limit".into());
    }
    let current_pane = current
        .ok_or_else(|| "run from the source pane; CREWDESK_PANE_ID is not set".to_string())?;
    if let Some(target_pane) = pane_opt
        && target_pane != current_pane
    {
        return Err("run from the source pane; --pane must equal CREWDESK_PANE_ID".into());
    }
    let title = title_opt
        .as_deref()
        .and_then(clean_title)
        .or_else(|| default_title(&file_path));
    Ok(ImageShowSpec {
        pane: current_pane,
        file_path,
        title,
    })
}

/// The caption a preview gets without an explicit title: the cleaned file name.
pub fn default_title(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(clean_title)
}

fn current_pane_from_env() -> Option<usize> {
    crate::brand::env_var("PANE_ID")
        .ok()
        .and_then(|v| crate::api::parse_pane_id(&v))
}

/// Send a spec to the daemon: re-encode, embed the title, and store it for the GUI float.
pub fn show_spec(spec: &ImageShowSpec) -> anyhow::Result<serde_json::Value> {
    let sent = send_preview(
        spec.pane,
        &spec.file_path,
        spec.title.as_deref(),
        crate::integrations::query,
    )?;
    Ok(sent.reply)
}

/// Show `path` in a floating image card over `pane` (for example `"p3"`). The pane must be
/// the caller's own (`CREWDESK_PANE_ID`); `title` defaults to the file name. Shared by the
/// `image show` CLI and the MCP tool.
pub fn show_for_pane(
    pane: &str,
    path: &Path,
    title: Option<&str>,
) -> anyhow::Result<serde_json::Value> {
    let mut args = vec![
        "--pane".to_string(),
        pane.to_string(),
        path.to_string_lossy().into_owned(),
    ];
    if let Some(title) = title {
        args.push("--title".into());
        args.push(title.to_string());
    }
    let cwd = std::env::current_dir().ok();
    let spec = parse_show_cli(&args, current_pane_from_env(), cwd.as_deref())
        .map_err(|e| anyhow::anyhow!(e))?;
    show_spec(&spec)
}

/// `crewdesk-hub image show PATH [--pane pN] [--title T]`. Same output and exit codes as
/// `run_cli`: 0 shown, 2 bad arguments, 1 daemon or image failure. `args` follow `show`.
pub fn run_show_cli(args: &[String]) -> anyhow::Result<i32> {
    let cwd = std::env::current_dir().ok();
    let spec = match parse_show_cli(args, current_pane_from_env(), cwd.as_deref()) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("crewdesk-hub image show: {err}");
            return Ok(2);
        }
    };
    match show_spec(&spec) {
        Ok(value) => {
            println!("{}", json!({ "result": value }));
            Ok(0)
        }
        Err(error) => {
            eprintln!("{}", json!({ "error": error.to_string() }));
            Ok(1)
        }
    }
}

#[cfg(test)]
#[path = "image_preview_tests.rs"]
mod tests;
