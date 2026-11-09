//! Client credentials are separate from the non-secret machines catalog.
use super::super::devices::{decode_hex, with_lan_lock};
use super::verifier::parse_fingerprint;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// A hub id is self-reported; an existing local certificate binding must not change.
#[derive(Debug)]
pub struct HubCertificateChanged;

impl HubCertificateChanged {
    pub fn message(&self, zh: bool) -> &'static str {
        if zh {
            "主機憑證已變更，請先移除此機器，再重新連線。"
        } else {
            "The hub's certificate changed. Remove the machine first, then connect again."
        }
    }
}

impl std::fmt::Display for HubCertificateChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The CLI displays this error directly; keep both languages and no peer data.
        write!(f, "{} / {}", self.message(false), self.message(true))
    }
}

impl std::error::Error for HubCertificateChanged {}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    pub fingerprint: String,
    pub device_id: String,
    pub token: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("device_id", &self.device_id)
            .field("token", &"[redacted]")
            .finish()
    }
}

impl Credentials {
    fn validate(&self) -> Result<()> {
        parse_fingerprint(&self.fingerprint)?;
        if decode_hex::<8>(&self.device_id).is_none()
            || !self.token.strip_prefix("cdt1_").is_some_and(|s| {
                s.len() == 43
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        {
            bail!("invalid client.json credentials; original file preserved");
        }
        Ok(())
    }
}

fn load_locked(
    locked: &super::super::devices::LockedLan<'_>,
) -> Result<BTreeMap<String, Credentials>> {
    let Some(bytes) = locked.read_optional("client.json", 1024 * 1024)? else {
        return Ok(BTreeMap::new());
    };
    let entries: BTreeMap<String, Credentials> = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("invalid client.json; original file preserved"))?;
    if entries.len() > 32 {
        bail!("client credential registry exceeds 32 hubs");
    }
    for (hub, entry) in &entries {
        if decode_hex::<16>(hub).is_none() {
            bail!("invalid client.json hub id; original file preserved");
        }
        entry.validate()?;
    }
    Ok(entries)
}

pub fn find_at(dir: &Path, hub: &str) -> Result<Option<Credentials>> {
    with_lan_lock(dir, |locked| Ok(load_locked(locked)?.remove(hub)))
}

pub fn get_at(dir: &Path, hub: &str) -> Result<Credentials> {
    find_at(dir, hub)?.ok_or_else(|| {
        anyhow::anyhow!("hub is not paired; use machine add lan://HOST:PORT to pair")
    })
}

pub fn save_at(dir: &Path, hub: &str, credentials: Credentials) -> Result<()> {
    if decode_hex::<16>(hub).is_none() {
        bail!("invalid hub id");
    }
    credentials.validate()?;
    with_lan_lock(dir, |locked| {
        let mut entries = load_locked(locked)?;
        entries.insert(hub.to_owned(), credentials);
        if entries.len() > 32 {
            bail!("client credential registry exceeds 32 hubs");
        }
        locked.write_atomic("client.json", &serde_json::to_vec_pretty(&entries)?)
    })
}

pub fn remove_at(dir: &Path, hub: &str) -> Result<()> {
    with_lan_lock(dir, |locked| {
        let mut entries = load_locked(locked)?;
        entries.remove(hub);
        locked.write_atomic("client.json", &serde_json::to_vec_pretty(&entries)?)
    })
}
