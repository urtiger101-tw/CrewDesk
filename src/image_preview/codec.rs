//! PNG/JPEG decode, box downscale, titled re-encode and the GUI-side title cache.
use super::{
    CANDIDATE_EDGES, MAX_FILE_BYTES, MAX_PNG_BYTES, MAX_PREVIEW_DIMENSION, MAX_RAW_DIMENSION,
    MAX_TITLE_CHARS,
};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

const TITLE_KEYWORD: &str = "Title";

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

/// Decode a PNG or JPEG (sniffed from the magic bytes) to RGBA8. Dimension limits are checked
/// from the header before any pixel buffer is allocated. JPEG EXIF orientation is not applied.
pub fn decode_image_to_rgba8(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        decode_jpeg_to_rgba8(bytes)
    } else {
        // PNG, or neither: `decode_to_rgba8` reports the signature error.
        decode_to_rgba8(bytes)
    }
}

fn decode_jpeg_to_rgba8(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    // The decoder is fed untrusted data: turn any internal panic into an error.
    crate::crash::catch_expected(|| {
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        decoder
            .decode_headers()
            .map_err(|e| format!("invalid JPEG: {e:?}"))?;
        let info = decoder
            .info()
            .ok_or_else(|| "invalid JPEG: no header".to_string())?;
        let (width, height) = (u32::from(info.width), u32::from(info.height));
        if width == 0 || height == 0 {
            return Err("image dimensions must be non-zero".to_string());
        }
        if width > MAX_RAW_DIMENSION || height > MAX_RAW_DIMENSION {
            return Err(format!(
                "image dimensions {width}x{height} exceed {MAX_RAW_DIMENSION} limit"
            ));
        }
        let size = decoder
            .output_buffer_size()
            .ok_or_else(|| "cannot calculate buffer size".to_string())?;
        if size != (width as usize) * (height as usize) * 4 {
            return Err("unsupported JPEG color space".to_string());
        }
        let mut rgba = vec![0u8; size];
        decoder
            .decode_into(&mut rgba)
            .map_err(|e| format!("invalid JPEG: {e:?}"))?;
        // Opaque: whatever the decoder wrote in the alpha slot, JPEG has no alpha.
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok((width, height, rgba))
    })
    .unwrap_or_else(|_| Err("invalid JPEG: decoder failed".to_string()))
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

    let mut file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("file exceeds 32 MiB limit".into());
    }
    prepare_preview_bytes(&canonical.to_string_lossy(), &bytes, title, max_edge)
}

/// Decode PNG/JPEG `bytes`, downscale until the re-encoded PNG fits the wire limits and embed
/// `title`. `key` is the lowercase hex SHA-256 of `key_source` (a canonical path for files, the
/// URL for downloads), so the same source always maps to the same preview slot.
pub fn prepare_preview_bytes(
    key_source: &str,
    bytes: &[u8],
    title: Option<&str>,
    max_edge: u32,
) -> Result<PreparedPreview, String> {
    let key = format!("{:x}", Sha256::digest(key_source.as_bytes()));
    let (src_w, src_h, rgba) = decode_image_to_rgba8(bytes)?;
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
