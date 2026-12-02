//! Daemon in-memory preview store, payload validation and the hub request handler.
use super::{
    MAX_PNG_BYTES, MAX_PREVIEW_DIMENSION, MAX_PREVIEWS, MAX_PREVIEWS_PER_PANE,
    MAX_TOTAL_STORE_BYTES, Snapshot,
};
use crate::api::{ApiError, ApiResult, Reply, lock, pane_id_str};
use crate::server::{Shared, State};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Cursor;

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

/// Store an already validated preview for a live `pane` and wake the desktop clients. Shared by
/// the `image-preview` request handler and the automatic image-link previews.
pub(crate) fn store_validated(
    state: &mut State,
    pane: usize,
    key: String,
    png: Vec<u8>,
    width: u32,
    height: u32,
    sha256: String,
) -> Result<(u64, u64), ApiError> {
    if !state.panes.contains_key(&pane) {
        return Err(ApiError::new(
            "not_found",
            format!("pane {} does not exist", pane_id_str(pane)),
        ));
    }
    let stored = state
        .image_previews
        .upsert(pane, key, png, width, height, sha256)?;
    state.desktop.invalidate();
    Ok(stored)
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
    let (id, revision) =
        store_validated(&mut state, pane, key, png, width, height, sha256.clone())?;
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
