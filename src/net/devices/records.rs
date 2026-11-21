//! The device registry file: record type, validated load/save, list and revoke.
use super::lock::{LockedLan, with_lan_lock};
use super::token::{decode_hex, valid_name};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::Path;

pub(super) const MAX_DEVICES_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceRecord {
    pub device_id: String,
    pub name: String,
    pub token_sha256: String,
    pub created: u64,
    pub last_seen: u64,
    pub last_ip: String,
    #[serde(default = "full_scope")]
    pub scope: String,
}

pub(super) fn full_scope() -> String {
    "full".into()
}

pub(super) fn load_locked(locked: &LockedLan<'_>) -> Result<Vec<DeviceRecord>> {
    let Some(bytes) = locked.read_optional("devices.json", MAX_DEVICES_BYTES)? else {
        return Ok(Vec::new());
    };
    let records: Vec<DeviceRecord> = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("invalid devices.json; original file preserved"))?;
    let mut ids = std::collections::HashSet::new();
    for record in &records {
        if decode_hex::<8>(&record.device_id).is_none()
            || decode_hex::<32>(&record.token_sha256).is_none()
            || !valid_name(&record.name)
            || record.last_ip.parse::<IpAddr>().is_err()
            || record.scope != "full"
            || !ids.insert(&record.device_id)
        {
            bail!("invalid devices.json; original file preserved");
        }
    }
    Ok(records)
}

pub(super) fn save_locked(locked: &LockedLan<'_>, records: &[DeviceRecord]) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(records)?;
    if bytes.len() as u64 > MAX_DEVICES_BYTES {
        bail!("device registry exceeds 1 MiB");
    }
    locked.write_atomic("devices.json", &bytes)
}

pub fn list_at(dir: &Path) -> Result<Vec<DeviceRecord>> {
    if !dir.join("devices.json").try_exists()? {
        return Ok(Vec::new());
    }
    with_lan_lock(dir, load_locked)
}

pub fn revoke_at(dir: &Path, id_or_name: &str) -> Result<usize> {
    with_lan_lock(dir, |locked| {
        let mut records = load_locked(locked)?;
        let index = records
            .iter()
            .position(|record| record.device_id == id_or_name);
        let index = match index {
            Some(index) => Some(index),
            None => {
                let mut matches = records
                    .iter()
                    .enumerate()
                    .filter(|(_, record)| record.name == id_or_name);
                let first = matches.next().map(|(index, _)| index);
                if matches.next().is_some() {
                    bail!("several devices have that name; use a device id from lan devices");
                }
                first
            }
        };
        if let Some(index) = index {
            records.remove(index);
            save_locked(locked, &records)?;
            return Ok(1);
        }
        Ok(0)
    })
}
