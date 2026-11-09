//! Short-lived pairing codes and TLS-exporter-bound HMAC proofs.

use super::devices::{LockedLan, decode_hex, hex, valid_name, with_lan_lock};
use super::proto::{PAIR_MAX_ATTEMPTS, PAIR_TTL_SECS};
use anyhow::{Result, anyhow, bail};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::path::Path;
use subtle::ConstantTimeEq;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PairingRecord {
    code: String,
    expires_unix: u64,
    attempts_left: u8,
}

pub struct PairingCode {
    pub code: String,
    pub expires_unix: u64,
}

fn sample(value: u32) -> Option<String> {
    // 2^32 contains 4294 complete groups of a million. Reject the tail.
    (value < 4_294_000_000).then(|| format!("{:06}", value % 1_000_000))
}

pub fn create_at(dir: &Path, now: u64) -> Result<PairingCode> {
    with_lan_lock(dir, |locked| {
        // An existing malformed state is never silently replaced.
        let _ = load_locked(locked)?;
        let code = loop {
            let mut bytes = [0u8; 4];
            getrandom::fill(&mut bytes)
                .map_err(|_| anyhow!("operating system randomness unavailable"))?;
            if let Some(code) = sample(u32::from_le_bytes(bytes)) {
                break code;
            }
        };
        let expires_unix = now
            .checked_add(PAIR_TTL_SECS)
            .ok_or_else(|| anyhow!("invalid clock"))?;
        let record = PairingRecord {
            code: code.clone(),
            expires_unix,
            attempts_left: PAIR_MAX_ATTEMPTS,
        };
        locked.write_atomic("pairing.json", &serde_json::to_vec(&record)?)?;
        Ok(PairingCode { code, expires_unix })
    })
}

fn load_locked(locked: &LockedLan<'_>) -> Result<Option<PairingRecord>> {
    let Some(bytes) = locked.read_optional("pairing.json", 4096)? else {
        return Ok(None);
    };
    let record: PairingRecord = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("invalid pairing.json; original file preserved"))?;
    if record.code.len() != 6
        || !record.code.bytes().all(|b| b.is_ascii_digit())
        || record.attempts_left > PAIR_MAX_ATTEMPTS
    {
        bail!("invalid pairing.json; original file preserved");
    }
    Ok(Some(record))
}

pub fn active_at(dir: &Path, now: u64) -> Result<bool> {
    if !dir.join("pairing.json").try_exists()? {
        return Ok(false);
    }
    with_lan_lock(dir, |locked| {
        let record = load_locked(locked)?;
        Ok(record.is_some_and(|r| r.expires_unix > now && r.attempts_left > 0))
    })
}

pub fn expire_at(dir: &Path, now: u64) -> Result<()> {
    with_lan_lock(dir, |locked| {
        if load_locked(locked)?.is_some_and(|r| r.expires_unix <= now || r.attempts_left == 0) {
            locked.remove("pairing.json")?;
        }
        Ok(())
    })
}

pub fn proof(code: &str, exporter: &[u8; 32], device_name: &str) -> String {
    // HMAC accepts every key length, including the fixed six ASCII bytes here.
    let mut mac = Hmac::<Sha256>::new_from_slice(code.as_bytes())
        .expect("HMAC-SHA256 accepts every key length");
    mac.update(b"crewdesk-pair-v1");
    mac.update(exporter);
    mac.update(device_name.as_bytes());
    hex(&mac.finalize().into_bytes())
}

fn matches_proof(
    record: &PairingRecord,
    now: u64,
    exporter: &[u8; 32],
    device_name: &str,
    received: &str,
) -> bool {
    let expected = decode_hex::<32>(&proof(&record.code, exporter, device_name))
        .expect("proof is a SHA256 hex digest");
    let received = decode_hex::<32>(received);
    let matches = bool::from(expected.ct_eq(&received.unwrap_or([0u8; 32])));
    matches
        && received.is_some()
        && valid_name(device_name)
        && record.expires_unix > now
        && record.attempts_left > 1
}

pub(crate) fn verify_locked(
    locked: &LockedLan<'_>,
    now: u64,
    exporter: &[u8; 32],
    device_name: &str,
    received: &str,
) -> Result<bool> {
    Ok(load_locked(locked)?
        .is_some_and(|record| matches_proof(&record, now, exporter, device_name, received)))
}

/// Account a rejected proof without issuing a credential. A proof that became
/// valid since the read-only check does not change the newly current pairing.
pub(super) fn record_rejection_at(
    dir: &Path,
    now: u64,
    exporter: &[u8; 32],
    device_name: &str,
    received: &str,
) -> Result<()> {
    with_lan_lock(dir, |locked| {
        let Some(mut record) = load_locked(locked)? else {
            return Ok(());
        };
        if record.expires_unix <= now || record.attempts_left <= 1 {
            return locked.remove("pairing.json");
        }
        if matches_proof(&record, now, exporter, device_name, received) {
            return Ok(());
        }
        record.attempts_left -= 1;
        locked.write_atomic("pairing.json", &serde_json::to_vec(&record)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::devices::{TestDir, authenticate_at};
    use crate::net::proto::{Auth, RejectCode};
    use std::fs;

    fn attempt(dir: &Path, code: &str, exporter: [u8; 32], now: u64) -> Option<RejectCode> {
        let auth = Auth::Pair {
            device_name: "laptop".into(),
            proof: proof(code, &exporter, "laptop"),
        };
        authenticate_at(dir, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), now)
            .unwrap()
            .err()
    }

    #[test]
    fn rejection_sampling_keeps_leading_zero_and_excludes_biased_tail() {
        assert_eq!(sample(0).as_deref(), Some("000000"));
        assert_eq!(sample(42).as_deref(), Some("000042"));
        assert_eq!(sample(4_293_999_999).as_deref(), Some("999999"));
        assert!(sample(4_294_000_000).is_none());
        assert!(sample(u32::MAX).is_none());
        // Every output occurs once in a complete accepted million-value block.
        let mut first_digit = [0usize; 10];
        for value in 0..1_000_000 {
            first_digit[(sample(value).unwrap().as_bytes()[0] - b'0') as usize] += 1;
        }
        assert_eq!(first_digit, [100_000; 10]);
    }

    #[test]
    fn creates_six_digits_and_fixed_ttl_attempt_budget() {
        let dir = TestDir::new();
        let code = create_at(&dir.0, 1000).unwrap();
        assert_eq!(code.code.len(), 6);
        assert!(code.code.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(code.expires_unix, 1300);
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.0.join("pairing.json")).unwrap()).unwrap();
        assert_eq!(record["attempts_left"], 5);
        assert!(active_at(&dir.0, 1299).unwrap());
        assert!(!active_at(&dir.0, 1300).unwrap());
    }

    #[test]
    fn each_failed_attempt_decrements_and_correct_fifth_attempt_is_rejected() {
        let dir = TestDir::new();
        let code = create_at(&dir.0, 1000).unwrap();
        for left in (1..=4).rev() {
            assert_eq!(
                attempt(&dir.0, &code.code, [9; 32], 1001),
                Some(RejectCode::PairingFailed)
            );
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.0.join("pairing.json")).unwrap()).unwrap();
            assert_eq!(record["attempts_left"], left);
        }
        assert_eq!(
            attempt(&dir.0, &code.code, [8; 32], 1001),
            Some(RejectCode::PairingFailed)
        );
        assert!(!dir.0.join("pairing.json").exists());
        assert!(!dir.0.join("devices.json").exists());
    }

    #[test]
    fn expired_missing_and_wrong_proof_have_same_rejection() {
        let dir = TestDir::new();
        assert_eq!(
            attempt(&dir.0, "000000", [8; 32], 1000),
            Some(RejectCode::PairingFailed)
        );
        let code = create_at(&dir.0, 1000).unwrap();
        assert_eq!(
            attempt(&dir.0, &code.code, [8; 32], 1300),
            Some(RejectCode::PairingFailed)
        );
        assert!(!dir.0.join("pairing.json").exists());
    }

    #[test]
    fn proof_is_bound_to_session_and_device_name_and_can_pair_on_fourth_try() {
        let dir = TestDir::new();
        let code = create_at(&dir.0, 1000).unwrap();
        assert_ne!(
            proof(&code.code, &[8; 32], "laptop"),
            proof(&code.code, &[9; 32], "laptop")
        );
        assert_ne!(
            proof(&code.code, &[8; 32], "laptop"),
            proof(&code.code, &[8; 32], "phone")
        );
        for _ in 0..3 {
            assert_eq!(
                attempt(&dir.0, &code.code, [9; 32], 1001),
                Some(RejectCode::PairingFailed)
            );
        }
        assert_eq!(attempt(&dir.0, &code.code, [8; 32], 1001), None);
        assert!(!dir.0.join("pairing.json").exists());
    }

    #[test]
    fn invalid_pairing_file_is_not_reset_by_create_or_expiry() {
        let dir = TestDir::new();
        fs::write(dir.0.join("pairing.json"), b"not-json").unwrap();
        assert!(create_at(&dir.0, 1000).is_err());
        assert!(expire_at(&dir.0, 1000).is_err());
        assert_eq!(fs::read(dir.0.join("pairing.json")).unwrap(), b"not-json");
    }

    #[test]
    fn expire_removes_only_expired_pairing() {
        let dir = TestDir::new();
        create_at(&dir.0, 1000).unwrap();
        expire_at(&dir.0, 1299).unwrap();
        assert!(dir.0.join("pairing.json").exists());
        expire_at(&dir.0, 1300).unwrap();
        assert!(!dir.0.join("pairing.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn pairing_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new();
        create_at(&dir.0, 1000).unwrap();
        assert_eq!(
            fs::metadata(dir.0.join("pairing.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}
