//! Device authentication: token and pairing-proof checks inside the LAN lock.
use super::lock::with_lan_lock;
use super::records::{DeviceRecord, MAX_DEVICES_BYTES, full_scope, load_locked, save_locked};
use super::token::{decode_hex, hex, new_token, random_hex};
use crate::net::proto::{Auth, Issued, RejectCode};
use anyhow::{Result, bail};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::path::Path;
use subtle::ConstantTimeEq;

const LAST_SEEN_INTERVAL: u64 = 60;

pub struct Authenticated {
    pub device_id: String,
    pub issued: Option<Issued>,
}

#[derive(Debug)]
pub(in crate::net) struct AuthRejection {
    pub code: RejectCode,
    pub count_failure: bool,
}

/// Successful pairing and registry creation are one serialized transaction. A
/// failed device write leaves the pairing unchanged; a failed pairing removal
/// rolls back the registry before returning any issued credential.
pub fn authenticate_at(
    dir: &Path,
    auth: &Auth,
    exporter: &[u8; 32],
    ip: IpAddr,
    now: u64,
) -> Result<Result<Authenticated, RejectCode>> {
    let result = authenticate_for_server_at(dir, auth, exporter, ip, now)?;
    // Direct callers account unsuccessful proofs here. The network server does
    // this on preflight rejection, never on a stale commit after admission.
    if matches!(&result, Err(error) if error.code == RejectCode::PairingFailed)
        && let Auth::Pair { device_name, proof } = auth
    {
        crate::net::pairing::record_rejection_at(dir, now, exporter, device_name, proof)?;
    }
    Ok(result.map_err(|error| error.code))
}

fn token_record(
    records: &[DeviceRecord],
    device_id: &str,
    token: &str,
) -> Result<usize, AuthRejection> {
    let index = records
        .iter()
        .position(|record| record.device_id == device_id);
    let expected = index
        .and_then(|index| decode_hex::<32>(&records[index].token_sha256))
        .unwrap_or([0; 32]);
    let actual: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    if bool::from(expected.ct_eq(&actual))
        && let Some(index) = index
    {
        return Ok(index);
    }
    Err(AuthRejection {
        code: RejectCode::Unauthorized,
        count_failure: index.is_some(),
    })
}

/// Read-only credential check. In particular, a valid pairing proof does not
/// consume the code, decrement attempts or create a device before admission.
pub(in crate::net) fn verify_at(
    dir: &Path,
    auth: &Auth,
    exporter: &[u8; 32],
    now: u64,
) -> Result<Result<(), AuthRejection>> {
    with_lan_lock(dir, |locked| {
        let records = load_locked(locked)?;
        Ok(match auth {
            Auth::Token { device_id, token } => {
                token_record(&records, device_id, token).map(|_| ())
            }
            Auth::Pair { device_name, proof } => {
                if crate::net::pairing::verify_locked(locked, now, exporter, device_name, proof)? {
                    Ok(())
                } else {
                    Err(AuthRejection {
                        code: RejectCode::PairingFailed,
                        count_failure: true,
                    })
                }
            }
        })
    })
}

pub(in crate::net) fn authenticate_for_server_at(
    dir: &Path,
    auth: &Auth,
    exporter: &[u8; 32],
    ip: IpAddr,
    now: u64,
) -> Result<Result<Authenticated, AuthRejection>> {
    with_lan_lock(dir, |locked| {
        let mut records = load_locked(locked)?;
        match auth {
            Auth::Token { device_id, token } => {
                let index = match token_record(&records, device_id, token) {
                    Ok(index) => index,
                    Err(error) => return Ok(Err(error)),
                };
                let record = &mut records[index];
                let device_id = record.device_id.clone();
                if now.saturating_sub(record.last_seen) >= LAST_SEEN_INTERVAL {
                    record.last_seen = now;
                    record.last_ip = ip.to_string();
                    save_locked(locked, &records)?;
                }
                Ok(Ok(Authenticated {
                    device_id,
                    issued: None,
                }))
            }
            Auth::Pair { device_name, proof } => {
                if !crate::net::pairing::verify_locked(locked, now, exporter, device_name, proof)? {
                    return Ok(Err(AuthRejection {
                        code: RejectCode::PairingFailed,
                        count_failure: true,
                    }));
                }
                let issued = Issued {
                    device_id: random_hex::<8>()?,
                    token: new_token()?,
                };
                if records.iter().any(|r| r.device_id == issued.device_id) {
                    bail!("random device identity collision");
                }
                let original = locked.read_optional("devices.json", MAX_DEVICES_BYTES)?;
                records.push(DeviceRecord {
                    device_id: issued.device_id.clone(),
                    name: device_name.clone(),
                    token_sha256: hex(&Sha256::digest(issued.token.as_bytes())),
                    created: now,
                    last_seen: now,
                    last_ip: ip.to_string(),
                    scope: full_scope(),
                });
                save_locked(locked, &records)?;
                if let Err(error) = locked.remove("pairing.json") {
                    match original {
                        Some(bytes) => locked.write_atomic("devices.json", &bytes)?,
                        None => locked.remove("devices.json")?,
                    }
                    return Err(error);
                }
                Ok(Ok(Authenticated {
                    device_id: issued.device_id.clone(),
                    issued: Some(issued),
                }))
            }
        }
    })
}
