//! Handshake messages for the LAN transport. Frames after `HelloResult::Accepted` are the
//! existing `crate::proto` frames, unchanged; the handshake itself is bounded by
//! `MAX_HANDSHAKE_BYTES` and `HANDSHAKE_TIMEOUT` because it runs before authentication.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{self, Read};
use std::time::Duration;

pub use crate::proto::write_msg;

pub const NET_PROTO: u32 = 1;
pub const MAX_HANDSHAKE_BYTES: usize = 4096;
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
pub const PAIR_TTL_SECS: u64 = 300;
pub const PAIR_MAX_ATTEMPTS: u8 = 5;
pub const CAPS: &[&str] = &["frames-v1", "api", "grid", "profiles"];

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClientHello {
    pub proto: u32,
    /// At most 64 characters, no control characters (checked by the hub).
    pub client_name: String,
    pub auth: Auth,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Auth {
    Token {
        device_id: String,
        token: String,
    },
    /// `proof` is the lowercase hex HMAC described in the pairing section of the spec.
    Pair {
        device_name: String,
        proof: String,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServerHello {
    pub proto: u32,
    pub hub_id: String,
    pub hub_name: String,
    pub caps: Vec<String>,
    pub result: HelloResult,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelloResult {
    /// `issued` is present only when a pairing succeeded.
    Accepted {
        issued: Option<Issued>,
    },
    Rejected {
        code: RejectCode,
    },
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Issued {
    pub device_id: String,
    pub token: String,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Token { device_id, .. } => f
                .debug_struct("Token")
                .field("device_id", device_id)
                .field("token", &"[redacted]")
                .finish(),
            Self::Pair { device_name, .. } => f
                .debug_struct("Pair")
                .field("device_name", device_name)
                .field("proof", &"[redacted]")
                .finish(),
        }
    }
}

impl std::fmt::Debug for Issued {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Issued")
            .field("device_id", &self.device_id)
            .field("token", &"[redacted]")
            .finish()
    }
}

/// `Unauthorized` covers both a wrong token and a revoked device, so the wire gives no oracle.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RejectCode {
    BadVersion,
    Unauthorized,
    PairingFailed,
    RateLimited,
    Busy,
    Forbidden,
}

/// `sha256:` followed by 64 lowercase hex digits of the DER certificate.
pub fn fingerprint(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    let mut out = String::from("sha256:");
    for byte in digest {
        // Writing into a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Reads one `u32-LE length + JSON` frame. The length is checked against `max` before any
/// allocation, so an unauthenticated peer cannot make the hub reserve more than `max` bytes.
pub fn read_limited<T: DeserializeOwned>(r: &mut dyn Read, max: usize) -> io::Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("handshake frame of {len} bytes exceeds the {max}-byte limit"),
        ));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    serde_json::from_slice(&body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn debug_redacts_token_and_pairing_proof() {
        let auth = Auth::Token {
            device_id: "device".into(),
            token: "secret-token-sentinel".into(),
        };
        let pair = Auth::Pair {
            device_name: "laptop".into(),
            proof: "secret-proof-sentinel".into(),
        };
        let issued = Issued {
            device_id: "device".into(),
            token: "secret-token-sentinel".into(),
        };
        let text = format!("{auth:?} {pair:?} {issued:?}");
        assert!(!text.contains("secret-token-sentinel"));
        assert!(!text.contains("secret-proof-sentinel"));
    }

    fn frame(body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(body);
        out
    }

    fn hello() -> ClientHello {
        ClientHello {
            proto: NET_PROTO,
            client_name: "laptop".into(),
            auth: Auth::Token {
                device_id: "d1".into(),
                token: "t".into(),
            },
        }
    }

    #[test]
    fn fingerprint_is_sha256_prefixed_lowercase_hex() {
        let fp = fingerprint(b"");
        assert_eq!(
            fp,
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let other = fingerprint(b"cert");
        assert_eq!(other.len(), "sha256:".len() + 64);
        assert!(
            other["sha256:".len()..]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }

    #[test]
    fn read_limited_round_trips_a_frame_within_the_limit() {
        let mut wire = Vec::new();
        crate::proto::write_msg(&mut wire, &hello()).unwrap();
        let got: ClientHello = read_limited(&mut Cursor::new(wire), MAX_HANDSHAKE_BYTES).unwrap();
        assert_eq!(got, hello());
    }

    #[test]
    fn read_limited_rejects_a_frame_over_the_limit_before_reading_its_body() {
        // Only the length prefix is supplied: the body must never be requested.
        let wire = (5000u32).to_le_bytes().to_vec();
        let err =
            read_limited::<ClientHello>(&mut Cursor::new(wire), MAX_HANDSHAKE_BYTES).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn read_limited_rejects_malformed_json() {
        let err = read_limited::<ClientHello>(&mut Cursor::new(frame(b"{nope")), 4096).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn client_hello_rejects_unknown_fields() {
        let json = r#"{"proto":1,"client_name":"x","auth":{"type":"token","device_id":"d","token":"t"},"extra":1}"#;
        assert!(serde_json::from_str::<ClientHello>(json).is_err());
    }

    #[test]
    fn auth_uses_a_snake_case_type_tag() {
        let value = serde_json::to_value(&hello().auth).unwrap();
        assert_eq!(value["type"], "token");
        let pair = Auth::Pair {
            device_name: "phone".into(),
            proof: "00".into(),
        };
        assert_eq!(serde_json::to_value(&pair).unwrap()["type"], "pair");
    }

    #[test]
    fn reject_codes_serialize_as_snake_case() {
        let json = serde_json::to_string(&RejectCode::PairingFailed).unwrap();
        assert_eq!(json, "\"pairing_failed\"");
    }

    #[test]
    fn capabilities_are_unique_and_protocol_is_version_one() {
        let mut seen = std::collections::BTreeSet::new();
        assert!(CAPS.iter().all(|c| seen.insert(*c)));
        assert_eq!(NET_PROTO, 1);
    }
}
