//! Bounded wire DTOs for Sigma generated image preview floats.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const MAX_PREVIEWS: usize = 64;
pub const MAX_PNG_BYTES: usize = 600 * 1024;
/// Longest edge of a preview. The PNG byte cap below still bounds the frame size; the
/// daemon falls back to smaller edges when a 1600 px encode does not fit.
pub const MAX_PREVIEW_DIMENSION: u32 = 1600;
/// Minimum grid frame size required to negotiate the `image_previews` capability.
pub const MIN_FRAME_BYTES: u32 = 896 * 1024;

pub mod base64_serde {
    use super::*;

    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(input: &[u8]) -> String {
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = chunk[0] as usize;
            let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
            let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[(n >> 18) & 63] as char);
            out.push(TABLE[(n >> 12) & 63] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(n >> 6) & 63] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[n & 63] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    pub fn decode(input: &str) -> Result<Vec<u8>, String> {
        let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        if !clean.len().is_multiple_of(4) {
            return Err("invalid base64 length".into());
        }
        let mut out = Vec::with_capacity(clean.len() / 4 * 3);
        let decode_byte = |b: u8| -> Result<u8, String> {
            match b {
                b'A'..=b'Z' => Ok(b - b'A'),
                b'a'..=b'z' => Ok(b - b'a' + 26),
                b'0'..=b'9' => Ok(b - b'0' + 52),
                b'+' => Ok(62),
                b'/' => Ok(63),
                b'=' => Ok(0),
                _ => Err(format!("invalid base64 character: {}", b as char)),
            }
        };
        for chunk in clean.chunks_exact(4) {
            let b0 = decode_byte(chunk[0])? as u32;
            let b1 = decode_byte(chunk[1])? as u32;
            let b2 = decode_byte(chunk[2])? as u32;
            let b3 = decode_byte(chunk[3])? as u32;
            let n = (b0 << 18) | (b1 << 12) | (b2 << 6) | b3;
            out.push(((n >> 16) & 255) as u8);
            if chunk[2] != b'=' {
                out.push(((n >> 8) & 255) as u8);
            }
            if chunk[3] != b'=' {
                out.push((n & 255) as u8);
            }
        }
        Ok(out)
    }

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let encoded = encode(bytes);
        serializer.serialize_str(&encoded)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        decode(&s).map_err(serde::de::Error::custom)
    }
}

/// One preview item over the wire.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ImagePreviewView {
    pub pane_id: u64,
    pub id: u64,
    pub revision: u64,
    #[serde(alias = "w")]
    pub width: u32,
    #[serde(alias = "h")]
    pub height: u32,
    pub sha256: String,
    #[serde(with = "base64_serde")]
    pub png: Vec<u8>,
}

/// Complete snapshot of generated image previews for one epoch.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub daemon_epoch: String,
    pub revision: u64,
    pub previews: Vec<ImagePreviewView>,
}

impl Snapshot {
    /// Receiver-side bounds check: untrusted external frame input.
    pub fn validate(&self) -> bool {
        self.daemon_epoch.len() <= 256
            && self.previews.len() <= MAX_PREVIEWS
            && self.previews.iter().all(|p| {
                p.width > 0
                    && p.width <= MAX_PREVIEW_DIMENSION
                    && p.height > 0
                    && p.height <= MAX_PREVIEW_DIMENSION
                    && !p.png.is_empty()
                    && p.png.len() <= MAX_PNG_BYTES
                    && p.sha256.len() == 64
                    && p.sha256.chars().all(|c| c.is_ascii_hexdigit())
            })
    }
}

/// One preview frame in a multi-frame revision stream.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ImagePreviewFrame {
    pub daemon_epoch: String,
    pub revision: u64,
    pub index: u32,
    pub count: u32,
    pub preview: ImagePreviewView,
}

impl ImagePreviewFrame {
    /// Receiver-side bounds check: untrusted external frame input.
    pub fn validate(&self) -> bool {
        self.daemon_epoch.len() <= 256
            && self.count > 0
            && (self.count as usize) <= MAX_PREVIEWS
            && self.index < self.count
            && self.preview.width > 0
            && self.preview.width <= MAX_PREVIEW_DIMENSION
            && self.preview.height > 0
            && self.preview.height <= MAX_PREVIEW_DIMENSION
            && !self.preview.png.is_empty()
            && self.preview.png.len() <= MAX_PNG_BYTES
            && self.preview.sha256.len() == 64
            && self.preview.sha256.chars().all(|c| c.is_ascii_hexdigit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_various_lengths() {
        for len in 0..64 {
            let sample: Vec<u8> = (0..len).map(|i| (i * 37 + 13) as u8).collect();
            let enc = base64_serde::encode(&sample);
            let dec = base64_serde::decode(&enc).expect("decode");
            assert_eq!(dec, sample);
        }
    }

    #[test]
    fn snapshot_validation_bounds() {
        let valid = Snapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            previews: vec![ImagePreviewView {
                pane_id: 1,
                id: 1,
                revision: 1,
                width: 800,
                height: 600,
                sha256: "0".repeat(64),
                png: vec![1, 2, 3],
            }],
        };
        assert!(valid.validate());

        let mut invalid_dim = valid.clone();
        invalid_dim.previews[0].width = 2000;
        assert!(!invalid_dim.validate());

        let mut invalid_hash = valid.clone();
        invalid_hash.previews[0].sha256 = "not-hex".into();
        assert!(!invalid_hash.validate());

        let mut empty_png = valid.clone();
        empty_png.previews[0].png.clear();
        assert!(!empty_png.validate());
    }

    #[test]
    fn frame_validation_bounds() {
        let preview = ImagePreviewView {
            pane_id: 1,
            id: 1,
            revision: 1,
            width: 800,
            height: 600,
            sha256: "0".repeat(64),
            png: vec![1, 2, 3],
        };
        let valid_frame = ImagePreviewFrame {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            index: 0,
            count: 2,
            preview: preview.clone(),
        };
        assert!(valid_frame.validate());

        let mut invalid_index = valid_frame.clone();
        invalid_index.index = 2; // index >= count
        assert!(!invalid_index.validate());

        let mut zero_count = valid_frame.clone();
        zero_count.count = 0;
        assert!(!zero_count.validate());

        let mut over_max = valid_frame.clone();
        over_max.count = (MAX_PREVIEWS + 1) as u32;
        assert!(!over_max.validate());
    }
}
