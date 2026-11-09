//! Non-secret connection metadata. LAN credentials live separately in lan/client.json.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_CATALOG: u64 = 1024 * 1024;
pub const MAX_MACHINES: usize = 32;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MachineKind {
    #[default]
    Ssh,
    Lan,
}

impl MachineKind {
    fn is_ssh(&self) -> bool {
        *self == Self::Ssh
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LanEndpoint {
    pub host: String,
    pub port: u16,
    pub hub_id: String,
}

pub fn validate_host(host: &str) -> Result<()> {
    if host.is_empty() || host.len() > 255 {
        bail!("LAN host must be a hostname or IP address of at most 255 bytes");
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return Ok(());
    }
    if !host.split('.').all(|part| {
        !part.is_empty()
            && part.len() <= 63
            && part
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && part
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        bail!("LAN host must be a valid hostname or IP address");
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub id: String,
    pub label: String,
    pub destination: String,
    pub binary: String,
    pub socket: Option<String>,
    pub ssh_config: Option<PathBuf>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "MachineKind::is_ssh")]
    pub kind: MachineKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan: Option<LanEndpoint>,
}

impl Machine {
    pub fn validate(&self) -> Result<()> {
        if !valid_id(&self.id) {
            bail!("invalid machine id: {}", self.id);
        }
        validate_label(&self.label)?;
        if self.kind == MachineKind::Lan {
            let endpoint = self.lan.as_ref().context("LAN endpoint is required")?;
            validate_host(&endpoint.host)?;
            if endpoint.port == 0
                || crate::net::devices::decode_hex::<16>(&endpoint.hub_id).is_none()
            {
                bail!("LAN endpoint requires port 1..65535 and a 32 lowercase hex hub id");
            }
            let expected = if endpoint.host.contains(':') {
                format!("[{}]:{}", endpoint.host, endpoint.port)
            } else {
                format!("{}:{}", endpoint.host, endpoint.port)
            };
            if self.destination != expected
                || !self.binary.is_empty()
                || self.socket.is_some()
                || self.ssh_config.is_some()
            {
                bail!(
                    "LAN machine cannot contain SSH settings and destination must match its endpoint"
                );
            }
            return Ok(());
        }
        if self.lan.is_some() {
            bail!("SSH machine cannot contain a LAN endpoint");
        }
        // OpenSSH receives this as exactly one destination argument after `--`.
        // Keep shell syntax, whitespace, URI options and leading flags out.
        if self.destination.is_empty()
            || self.destination.len() > 255
            || self.destination.starts_with('-')
            || !self.destination.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'@' | b'.' | b'_' | b'-' | b':' | b'[' | b']')
            })
        {
            bail!(
                "SSH destination must be a host alias or user@host; configure ports in SSH config"
            );
        }
        validate_text(&self.binary, 2048, "remote binary")?;
        if self.binary.starts_with('-')
            || self.binary.starts_with('~')
            || (self.binary.contains('/') && !self.binary.starts_with('/'))
            || self.binary.contains('\\')
        {
            bail!("remote binary must be a command name or absolute POSIX path");
        }
        if let Some(socket) = &self.socket {
            crate::ipc::validate_base_name(socket)?;
        }
        if self.ssh_config.as_ref().is_some_and(|p| !p.is_absolute()) {
            bail!("SSH config path must be absolute");
        }
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix('m')
        .is_some_and(|n| !n.starts_with('0') && n.parse::<u64>().is_ok_and(|n| n > 0))
}

pub fn validate_text(value: &str, max: usize, name: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > max || value.chars().any(char::is_control) {
        bail!("{name} must be non-empty, at most {max} bytes and contain no control characters");
    }
    Ok(())
}

pub fn validate_label(label: &str) -> Result<()> {
    validate_text(label, 160, "label")?;
    if label != label.trim() || label == "local" || valid_id(label) {
        bail!("label cannot have surrounding spaces or use the reserved local/mN names");
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    version: u32,
    next_id: u64,
    pub machines: Vec<Machine>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: 1,
            next_id: 1,
            machines: Vec::new(),
        }
    }
}

impl Catalog {
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.version, 1 | 2) || self.machines.len() > MAX_MACHINES || self.next_id == 0
        {
            bail!("unsupported or invalid machines catalog");
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut labels = std::collections::BTreeSet::new();
        for machine in &self.machines {
            machine.validate()?;
            if !ids.insert(&machine.id) || !labels.insert(&machine.label) {
                bail!("duplicate machine id or label in catalog");
            }
            let number = machine.id[1..].parse::<u64>()?;
            if number >= self.next_id {
                bail!("catalog next_id must exceed all saved machine ids");
            }
        }
        Ok(())
    }

    pub fn select(&self, selector: &str, enabled: bool) -> Result<&Machine> {
        let found = self
            .machines
            .iter()
            .find(|m| m.id == selector || m.label == selector)
            .with_context(|| format!("saved machine not found: {selector}"))?;
        if enabled && !found.enabled {
            bail!("machine {} is disabled", found.id);
        }
        Ok(found)
    }

    pub fn add(&mut self, mut machine: Machine) -> Result<Machine> {
        if self.machines.len() >= MAX_MACHINES {
            bail!("at most {MAX_MACHINES} saved machines are supported");
        }
        if self.machines.iter().any(|m| m.label == machine.label) {
            bail!("machine label already exists: {}", machine.label);
        }
        let next = self
            .next_id
            .checked_add(1)
            .context("machine id space exhausted")?;
        machine.id = format!("m{}", self.next_id);
        machine.validate()?;
        self.next_id = next;
        self.machines.push(machine.clone());
        self.version = if self.machines.iter().any(|m| m.kind == MachineKind::Lan) {
            2
        } else {
            1
        };
        Ok(machine)
    }
}

pub fn path() -> Result<PathBuf> {
    Ok(crate::brand::paths()?.machines.clone())
}

pub fn load(path: &Path) -> Result<Catalog> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Catalog::default()),
        Err(e) => return Err(e).context("open machine catalog"),
    };
    let mut bytes = Vec::new();
    file.take(MAX_CATALOG + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CATALOG {
        bail!("machine catalog exceeds 1 MiB");
    }
    let catalog: Catalog =
        serde_json::from_slice(&bytes).context("invalid machines.json; original file preserved")?;
    catalog.validate()?;
    Ok(catalog)
}

/// Serialize read/modify/write and replace the entire validated catalog atomically.
pub fn edit<T>(path: &Path, change: impl FnOnce(&mut Catalog) -> Result<T>) -> Result<T> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let lock_path = path.with_extension("json.lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options.open(lock_path)?;
    lock.lock()?;
    let mut catalog = load(path)?;
    let value = change(&mut catalog)?;
    catalog.version = if catalog.machines.iter().any(|m| m.kind == MachineKind::Lan) {
        2
    } else {
        1
    };
    catalog.validate()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temporary = parent.join(format!(".crew-machines-{}-{stamp}.tmp", std::process::id()));
    let result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        serde_json::to_writer_pretty(&mut file, &catalog)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    drop(lock);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Machine {
        Machine {
            id: "m1".into(),
            label: "Build machine".into(),
            destination: "user@workbox".into(),
            binary: "/opt/Crew space/crew".into(),
            socket: None,
            ssh_config: None,
            enabled: true,
            kind: MachineKind::Ssh,
            lan: None,
        }
    }

    #[test]
    fn legacy_catalog_defaults_to_ssh_without_lan_endpoint() {
        let catalog: Catalog = serde_json::from_str(
            r#"{
                "version": 1,
                "next_id": 2,
                "machines": [{
                    "id": "m1",
                    "label": "Build machine",
                    "destination": "user@workbox",
                    "binary": "/opt/Crew space/crew",
                    "socket": null,
                    "ssh_config": null,
                    "enabled": true
                }]
            }"#,
        )
        .unwrap();
        catalog.validate().unwrap();
        assert_eq!(catalog.machines, vec![machine()]);
        let saved = serde_json::to_value(&catalog).unwrap();
        assert_eq!(saved["version"], 1);
        assert!(saved["machines"][0].get("kind").is_none());
        assert!(saved["machines"][0].get("lan").is_none());
    }

    #[test]
    fn lan_machine_serde_round_trip_preserves_endpoint() {
        let mut machine = machine();
        machine.kind = MachineKind::Lan;
        machine.destination = "127.0.0.1:7443".into();
        machine.binary.clear();
        machine.lan = Some(LanEndpoint {
            host: "127.0.0.1".into(),
            port: 7443,
            hub_id: "0123456789abcdef0123456789abcdef".into(),
        });
        let saved = serde_json::to_value(&machine).unwrap();
        assert_eq!(saved["kind"], "lan");
        assert_eq!(saved["lan"]["host"], "127.0.0.1");
        assert_eq!(saved["lan"]["port"], 7443);
        assert_eq!(serde_json::from_value::<Machine>(saved).unwrap(), machine);
    }

    #[test]
    fn machine_contract_rejects_unknown_kind_and_endpoint_fields() {
        let mut saved = serde_json::to_value(machine()).unwrap();
        saved["kind"] = serde_json::json!("http");
        assert!(serde_json::from_value::<Machine>(saved).is_err());
        assert!(
            serde_json::from_value::<LanEndpoint>(serde_json::json!({
                "host": "localhost",
                "port": 7443,
                "hub_id": "0123456789abcdef0123456789abcdef",
                "token": "credentials-are-not-machine-metadata"
            }))
            .is_err()
        );
    }

    #[test]
    fn selectors_and_ids_are_unambiguous_and_never_reused() {
        let mut catalog = Catalog::default();
        let first = catalog.add(machine()).unwrap();
        assert_eq!(
            catalog.select(&first.id, true).unwrap().label,
            "Build machine"
        );
        assert!(catalog.add(machine()).is_err());
        catalog.machines.clear();
        assert_eq!(catalog.add(machine()).unwrap().id, "m2");
        catalog.machines[0].enabled = false;
        assert!(catalog.select("m2", true).is_err());
        assert!(catalog.select("m2", false).is_ok());
    }

    #[test]
    fn lan_validation_and_catalog_version_preserve_ssh_downgrade_format() {
        let mut lan = machine();
        lan.kind = MachineKind::Lan;
        lan.destination = "localhost:7443".into();
        lan.binary.clear();
        lan.lan = Some(LanEndpoint {
            host: "localhost".into(),
            port: 7443,
            hub_id: "ab".repeat(16),
        });
        lan.validate().unwrap();
        let mut catalog = Catalog::default();
        catalog.add(lan.clone()).unwrap();
        assert_eq!(serde_json::to_value(&catalog).unwrap()["version"], 2);
        for host in [
            "",
            "-host",
            "host-",
            "a..b",
            "user@host",
            "$(id)",
            "bad host",
        ] {
            let mut bad = lan.clone();
            bad.lan.as_mut().unwrap().host = host.into();
            assert!(bad.validate().is_err(), "{host}");
        }
        let mut bad = lan.clone();
        bad.lan.as_mut().unwrap().port = 0;
        assert!(bad.validate().is_err());
        bad = lan.clone();
        bad.lan.as_mut().unwrap().hub_id = "not-a-hub".into();
        assert!(bad.validate().is_err());
        bad = lan;
        bad.socket = Some("crewdesk-invalid-lan.sock".into());
        assert!(bad.validate().is_err());
        for host in ["::1", "127.0.0.1", "workbox", "workbox.example"] {
            validate_host(host).unwrap();
        }
    }

    #[test]
    fn reject_ssh_option_injection_and_invalid_catalog() {
        for destination in [
            "-oProxyCommand=touch",
            "host;id",
            "host\nother",
            "a b",
            "$(id)",
            "ssh://a",
        ] {
            let mut m = machine();
            m.destination = destination.into();
            assert!(m.validate().is_err());
        }
        for label in ["local", "m1", " ", "label\u{1b}", " x"] {
            assert!(validate_label(label).is_err());
        }
        let mut catalog = Catalog::default();
        catalog.add(machine()).unwrap();
        catalog.machines.push(catalog.machines[0].clone());
        assert!(catalog.validate().is_err());
    }
}
