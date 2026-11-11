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
pub const RETRY_DIMENSIONS: [u32; 2] = [768, 512];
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
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Balanced);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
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
    let candidate_edges = [
        MAX_PREVIEW_DIMENSION,
        RETRY_DIMENSIONS[0],
        RETRY_DIMENSIONS[1],
    ];
    for max_edge in candidate_edges {
        let (dst_w, dst_h) = scale_dimensions(src_w, src_h, max_edge);
        let scaled_rgba = box_downscale_rgba8(&rgba, src_w, src_h, dst_w, dst_h);
        let encoded = encode_rgba8_to_png(dst_w, dst_h, &scaled_rgba)?;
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
    Err("encoded image exceeds 600 KiB limit after downscaling".into())
}

pub fn run_cli(args: &[String], current: Option<usize>) -> anyhow::Result<i32> {
    let spec = match parse_cli(args, current) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("crewdesk-hub integration: {err}");
            return Ok(2);
        }
    };
    let prepared = match prepare_preview(&spec.file_path) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("{}", json!({ "error": err }));
            return Ok(1);
        }
    };
    let request = crate::api::Request::ImagePreview {
        pane: spec.pane,
        key: prepared.key,
        png: prepared.png,
        w: prepared.width,
        h: prepared.height,
        sha256: prepared.sha256,
    };
    match crate::integrations::query(request) {
        Ok(value) => {
            println!("{}", json!({ "result": value }));
            Ok(0)
        }
        Err(error) => {
            eprintln!("{}", json!({ "error": error }));
            Ok(1)
        }
    }
}

#[cfg(test)]
#[path = "image_preview_tests.rs"]
mod tests;
