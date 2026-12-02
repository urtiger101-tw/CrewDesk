//! Daemon store, validation, and CLI helpers for Sigma generated image preview floats.
pub(crate) mod auto;
mod cli;
mod codec;
mod fetch;
mod link;
mod show;
mod store;

pub use crewdesk_proto::image_preview::{
    ImagePreviewFrame, ImagePreviewView, MAX_PNG_BYTES, MAX_PREVIEW_DIMENSION, MAX_PREVIEWS,
    MIN_FRAME_BYTES, Snapshot,
};

pub use auto::ImageLinks;
pub use cli::{
    ImagePreviewCliSpec, SendPreviewError, SentPreview, parse_cli, run_cli, send_preview,
};
pub use codec::{
    PreparedPreview, box_downscale_rgba8, clean_title, decode_image_to_rgba8, decode_to_rgba8,
    encode_rgba8_to_png, encode_rgba8_to_png_titled, note_png_title, png_title, prepare_preview,
    prepare_preview_bytes, prepare_preview_capped, prepare_preview_titled, title_of,
};
pub use fetch::{MAX_DOWNLOAD_BYTES, fetch_image};
pub use link::{ImageLink, find_image_links, resolve_local};
pub use show::{
    ImageShowSpec, default_title, parse_show_cli, run_show_cli, show_for_pane, show_spec,
};
pub use store::{Store, StoredPreview, handle, is_canonical_hex_key, validate_image_payload};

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
pub const MAX_PREVIEWS_PER_PANE: usize = 4;
pub const MAX_TOTAL_STORE_BYTES: usize = 16 * 1024 * 1024;

#[cfg(test)]
mod tests;
