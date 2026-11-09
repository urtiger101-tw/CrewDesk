//! Serialized LAN state and the hub's hash-only device registry.

use super::proto::{Auth, Issued, RejectCode};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::Path;
use subtle::ConstantTimeEq;

const MAX_DEVICES_BYTES: u64 = 1024 * 1024;
const LAST_SEEN_INTERVAL: u64 = 60;
const LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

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

fn full_scope() -> String {
    "full".into()
}

pub struct Authenticated {
    pub device_id: String,
    pub issued: Option<Issued>,
}

#[derive(Debug)]
pub(super) struct AuthRejection {
    pub code: RejectCode,
    pub count_failure: bool,
}

/// This value exists only while the stable `lan/.lock` is held. All LAN writers
/// use that same lock, including writes to different state files.
pub struct LockedLan<'a> {
    dir: &'a Path,
}

pub fn with_lan_lock<T>(dir: &Path, change: impl FnOnce(&LockedLan<'_>) -> Result<T>) -> Result<T> {
    super::permissions::ensure_lan_dir(dir)
        .map_err(|error| anyhow!("LAN storage permissions: {error}"))?;
    with_file_lock(dir, change)
}

pub(crate) fn with_profile_lock<T>(
    dir: &Path,
    change: impl FnOnce(&LockedLan<'_>) -> Result<T>,
) -> Result<T> {
    fs::create_dir_all(dir)?;
    with_file_lock(dir, change)
}

fn with_file_lock<T>(dir: &Path, change: impl FnOnce(&LockedLan<'_>) -> Result<T>) -> Result<T> {
    with_file_lock_timeout(dir, LOCK_TIMEOUT, change)
}

fn with_file_lock_timeout<T>(
    dir: &Path,
    timeout: std::time::Duration,
    change: impl FnOnce(&LockedLan<'_>) -> Result<T>,
) -> Result<T> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options.open(dir.join(".lock"))?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(fs::TryLockError::WouldBlock) => bail!("private storage lock timed out"),
            Err(fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    let result = change(&LockedLan { dir });
    drop(lock);
    result
}

impl LockedLan<'_> {
    pub fn read_optional(&self, name: &str, max: u64) -> Result<Option<Vec<u8>>> {
        let file = match File::open(self.dir.join(name)) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("open LAN state"),
        };
        super::permissions::verify_private(&self.dir.join(name), false)
            .map_err(|error| anyhow!("private state permissions: {error}"))?;
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            bail!("LAN state exceeds its size limit");
        }
        Ok(Some(bytes))
    }

    pub fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let temporary = self
            .dir
            .join(format!(".{name}-{}.tmp", random_hex::<16>()?));
        let result = (|| -> Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            super::permissions::restrict_private(&temporary, false)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, self.dir.join(name))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.dir.join(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("remove LAN state"),
        }
    }
}

pub(crate) fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("operating system randomness unavailable"))?;
    Ok(hex(&bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 15) as usize] as char);
    }
    out
}

pub(crate) fn decode_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 {
        return None;
    }
    let mut result = [0u8; N];
    for (i, pair) in text.as_bytes().chunks_exact(2).enumerate() {
        let digit = |b| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        };
        result[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(result)
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

fn load_locked(locked: &LockedLan<'_>) -> Result<Vec<DeviceRecord>> {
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

fn save_locked(locked: &LockedLan<'_>, records: &[DeviceRecord]) -> Result<()> {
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

fn new_token() -> Result<String> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("operating system randomness unavailable"))?;
    let mut out = String::from("cdt1_");
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(a >> 2) as usize] as char);
        out.push(ALPHABET[((a & 3) << 4 | b >> 4) as usize] as char);
        if chunk.len() >= 2 {
            out.push(ALPHABET[((b & 15) << 2 | c >> 6) as usize] as char);
        }
        if chunk.len() == 3 {
            out.push(ALPHABET[(c & 63) as usize] as char);
        }
    }
    Ok(out)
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
        super::pairing::record_rejection_at(dir, now, exporter, device_name, proof)?;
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
pub(super) fn verify_at(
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
                if super::pairing::verify_locked(locked, now, exporter, device_name, proof)? {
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

pub(super) fn authenticate_for_server_at(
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
                if !super::pairing::verify_locked(locked, now, exporter, device_name, proof)? {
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

#[cfg(test)]
pub(super) struct TestDir(pub std::path::PathBuf);

#[cfg(test)]
impl TestDir {
    pub fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("crewdesk-lan-{}", random_hex::<16>().unwrap()));
        fs::create_dir_all(&path).unwrap();
        super::permissions::restrict_private(&path, true).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        if let Ok(root) = fs::canonicalize(std::env::temp_dir())
            && self.0.parent() == Some(root.as_path())
            && self
                .0
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("crewdesk-lan-"))
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::pairing;

    #[test]
    fn reverify_pairing_preflight_is_read_only_and_competing_commit_wins_once() {
        let dir = TestDir::new();
        let code = pairing::create_at(&dir.0, 1000).unwrap();
        let auth = Auth::Pair {
            device_name: "laptop".into(),
            proof: pairing::proof(&code.code, &[8; 32], "laptop"),
        };
        let before = fs::read(dir.0.join("pairing.json")).unwrap();
        let modified = fs::metadata(dir.0.join("pairing.json"))
            .unwrap()
            .modified()
            .unwrap();
        for _ in 0..5 {
            verify_at(&dir.0, &auth, &[8; 32], 1001).unwrap().unwrap();
        }
        assert_eq!(fs::read(dir.0.join("pairing.json")).unwrap(), before);
        assert_eq!(
            fs::metadata(dir.0.join("pairing.json"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert!(!dir.0.join("devices.json").exists());
        let winner = authenticate_at(&dir.0, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), 1001)
            .unwrap()
            .ok()
            .unwrap();
        let registry = fs::read(dir.0.join("devices.json")).unwrap();
        let rejected =
            authenticate_for_server_at(&dir.0, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), 1001)
                .unwrap()
                .err()
                .unwrap();
        assert_eq!(rejected.code, RejectCode::PairingFailed);
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), registry);
        let records = list_at(&dir.0).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].device_id, winner.device_id);
    }

    #[test]
    fn reverify_token_preflight_does_not_touch_metadata_and_commit_rechecks_revocation() {
        let dir = TestDir::new();
        let issued = pair(&dir.0, 1000);
        let auth = Auth::Token {
            device_id: issued.device_id.clone(),
            token: issued.token,
        };
        let before = fs::read(dir.0.join("devices.json")).unwrap();
        let modified = fs::metadata(dir.0.join("devices.json"))
            .unwrap()
            .modified()
            .unwrap();
        verify_at(&dir.0, &auth, &[8; 32], 1060).unwrap().unwrap();
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), before);
        assert_eq!(
            fs::metadata(dir.0.join("devices.json"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        revoke_at(&dir.0, &issued.device_id).unwrap();
        let revoked = fs::read(dir.0.join("devices.json")).unwrap();
        let rejected =
            authenticate_for_server_at(&dir.0, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), 1060)
                .unwrap()
                .err()
                .unwrap();
        assert_eq!(rejected.code, RejectCode::Unauthorized);
        assert!(!rejected.count_failure);
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), revoked);
    }

    #[test]
    fn reverify_stale_pairing_commit_does_not_spend_a_replacement_codes_attempts() {
        let dir = TestDir::new();
        let code = pairing::create_at(&dir.0, 1000).unwrap();
        let auth = Auth::Pair {
            device_name: "laptop".into(),
            proof: pairing::proof(&code.code, &[8; 32], "laptop"),
        };
        verify_at(&dir.0, &auth, &[8; 32], 1001).unwrap().unwrap();
        let replacement = serde_json::to_vec(&serde_json::json!({
            "code": if code.code == "000000" { "000001" } else { "000000" },
            "expires_unix": 1300, "attempts_left": 5
        }))
        .unwrap();
        with_lan_lock(&dir.0, |locked| {
            locked.write_atomic("pairing.json", &replacement)
        })
        .unwrap();
        let rejected =
            authenticate_for_server_at(&dir.0, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), 1001)
                .unwrap()
                .err()
                .unwrap();
        assert_eq!(rejected.code, RejectCode::PairingFailed);
        assert_eq!(fs::read(dir.0.join("pairing.json")).unwrap(), replacement);
        assert!(!dir.0.join("devices.json").exists());
    }

    #[cfg(windows)]
    #[test]
    fn security_lan_storage_has_protected_owner_only_acl() {
        let root = TestDir::new();
        let dir = root.0.join("lan");
        with_lan_lock(&dir, |locked| locked.write_atomic("secret", b"sentinel")).unwrap();
        let output = std::process::Command::new(
            std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        )
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; $me=[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value; foreach($p in @($env:LAN_ACL_TEST_PATH, (Join-Path $env:LAN_ACL_TEST_PATH 'secret'))) { $a=if([System.IO.Directory]::Exists($p)){[System.IO.Directory]::GetAccessControl($p)}else{[System.IO.File]::GetAccessControl($p)}; if(-not $a.AreAccessRulesProtected){throw 'inherited ACL'}; foreach($r in $a.GetAccessRules($true,$true,[System.Security.Principal.SecurityIdentifier])) { if($r.IdentityReference.Value -notin @($me,'S-1-5-18')){throw 'unexpected ACL principal'} } }"
        ])
        .env("LAN_ACL_TEST_PATH", dir.to_string_lossy().trim_start_matches(r"\\?\"))
        .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn security_duplicate_device_names_require_an_id_without_changing_registry() {
        let dir = TestDir::new();
        let first = pair(&dir.0, 1000);
        let second = pair(&dir.0, 1001);
        let before = fs::read(dir.0.join("devices.json")).unwrap();
        let error = revoke_at(&dir.0, "laptop").unwrap_err();
        assert!(error.to_string().contains("device id"));
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), before);
        assert_eq!(revoke_at(&dir.0, &first.device_id).unwrap(), 1);
        assert_eq!(list_at(&dir.0).unwrap()[0].device_id, second.device_id);
    }

    #[test]
    fn security_token_authentication_rate_limits_last_seen_writes() {
        let dir = TestDir::new();
        let issued = pair(&dir.0, 1000);
        let auth = Auth::Token {
            device_id: issued.device_id,
            token: issued.token,
        };
        let before = fs::read(dir.0.join("devices.json")).unwrap();
        let modified = fs::metadata(dir.0.join("devices.json"))
            .unwrap()
            .modified()
            .unwrap();
        for now in 1001..1060 {
            assert!(
                authenticate_at(&dir.0, &auth, &[0; 32], "127.0.0.2".parse().unwrap(), now)
                    .unwrap()
                    .is_ok()
            );
        }
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), before);
        assert_eq!(
            fs::metadata(dir.0.join("devices.json"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert!(
            authenticate_at(&dir.0, &auth, &[0; 32], "127.0.0.2".parse().unwrap(), 1060)
                .unwrap()
                .is_ok()
        );
        let records = list_at(&dir.0).unwrap();
        assert_eq!(records[0].last_seen, 1060);
        assert_eq!(records[0].last_ip, "127.0.0.2");
    }

    #[test]
    fn security_contended_lock_times_out_instead_of_stalling_forever() {
        let dir = TestDir::new();
        with_lan_lock(&dir.0, |_| Ok(())).unwrap();
        let held = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.0.join(".lock"))
            .unwrap();
        held.lock().unwrap();
        let path = dir.0.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = tx.send(with_lan_lock(&path, |_| Ok(())));
        });
        let result = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(held);
        worker.join().unwrap();
        assert!(
            result
                .expect("lock wait did not time out")
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
    }

    fn pair(dir: &Path, now: u64) -> Issued {
        let code = pairing::create_at(dir, now).unwrap();
        let proof = pairing::proof(&code.code, &[8; 32], "laptop");
        authenticate_at(
            dir,
            &Auth::Pair {
                device_name: "laptop".into(),
                proof,
            },
            &[8; 32],
            "127.0.0.1".parse().unwrap(),
            now,
        )
        .unwrap()
        .ok()
        .unwrap()
        .issued
        .unwrap()
    }

    #[test]
    fn pairing_issues_hash_only_registry_and_token_auth_touches_metadata() {
        let dir = TestDir::new();
        let issued = pair(&dir.0, 1000);
        assert_eq!(issued.token.len(), 48);
        assert!(issued.token.starts_with("cdt1_"));
        assert!(
            issued.token[5..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        let saved = fs::read_to_string(dir.0.join("devices.json")).unwrap();
        assert!(!saved.contains(&issued.token));
        assert!(!dir.0.join("pairing.json").exists());
        let auth = Auth::Token {
            device_id: issued.device_id.clone(),
            token: issued.token,
        };
        let accepted = authenticate_at(&dir.0, &auth, &[0; 32], "::1".parse().unwrap(), 1060)
            .unwrap()
            .ok()
            .unwrap();
        assert!(accepted.issued.is_none());
        let records = list_at(&dir.0).unwrap();
        assert_eq!(records[0].last_seen, 1060);
        assert_eq!(records[0].last_ip, "::1");
        assert_eq!(records[0].scope, "full");
    }

    #[test]
    fn unknown_bad_and_revoked_tokens_have_same_rejection() {
        let dir = TestDir::new();
        let issued = pair(&dir.0, 1000);
        let check = |device_id, token| {
            authenticate_at(
                &dir.0,
                &Auth::Token { device_id, token },
                &[0; 32],
                "127.0.0.1".parse().unwrap(),
                1001,
            )
            .unwrap()
            .err()
            .unwrap()
        };
        assert_eq!(
            check("0000000000000000".into(), issued.token.clone()),
            RejectCode::Unauthorized
        );
        assert_eq!(
            check(issued.device_id.clone(), "wrong".into()),
            RejectCode::Unauthorized
        );
        assert_eq!(revoke_at(&dir.0, "laptop").unwrap(), 1);
        assert_eq!(
            check(issued.device_id, issued.token),
            RejectCode::Unauthorized
        );
    }

    #[test]
    fn malformed_device_registry_is_preserved_and_pairing_is_not_consumed() {
        let dir = TestDir::new();
        fs::write(dir.0.join("devices.json"), b"not-json").unwrap();
        let code = pairing::create_at(&dir.0, 1000).unwrap();
        let auth = Auth::Pair {
            device_name: "laptop".into(),
            proof: pairing::proof(&code.code, &[8; 32], "laptop"),
        };
        assert!(
            authenticate_at(&dir.0, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), 1001).is_err()
        );
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), b"not-json");
        assert!(pairing::active_at(&dir.0, 1001).unwrap());
    }

    #[test]
    fn failed_device_commit_keeps_pairing_and_returns_no_credential() {
        let dir = TestDir::new();
        // Compact JSON is valid input, but its pretty-printed update exceeds
        // the size cap. This exercises a real device-commit failure.
        let record = DeviceRecord {
            device_id: "0000000000000000".into(),
            name: "n".repeat(64),
            token_sha256: "0".repeat(64),
            created: 1,
            last_seen: 1,
            last_ip: "127.0.0.1".into(),
            scope: "full".into(),
        };
        let records: Vec<_> = (0..3500)
            .map(|number| {
                let mut next = record.clone();
                next.device_id = format!("{number:016x}");
                next
            })
            .collect();
        let bytes = serde_json::to_vec(&records).unwrap();
        assert!(bytes.len() as u64 <= MAX_DEVICES_BYTES);
        assert!(serde_json::to_vec_pretty(&records).unwrap().len() as u64 > MAX_DEVICES_BYTES);
        fs::write(dir.0.join("devices.json"), &bytes).unwrap();
        let code = pairing::create_at(&dir.0, 1000).unwrap();
        let name = "n".repeat(64);
        let auth = Auth::Pair {
            device_name: name.clone(),
            proof: pairing::proof(&code.code, &[8; 32], &name),
        };
        let original_pairing = fs::read(dir.0.join("pairing.json")).unwrap();
        assert!(
            authenticate_at(&dir.0, &auth, &[8; 32], "127.0.0.1".parse().unwrap(), 1001).is_err()
        );
        assert_eq!(
            fs::read(dir.0.join("pairing.json")).unwrap(),
            original_pairing
        );
        assert_eq!(fs::read(dir.0.join("devices.json")).unwrap(), bytes);
    }

    #[test]
    fn lock_serializes_independent_read_modify_write_handles() {
        let dir = TestDir::new();
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let path = dir.0.clone();
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        with_file_lock_timeout(
                            &path,
                            std::time::Duration::from_secs(60),
                            |locked| {
                                let count = locked
                                    .read_optional("counter", 32)?
                                    .map(|b| String::from_utf8(b).unwrap().parse::<u32>().unwrap())
                                    .unwrap_or(0);
                                locked.write_atomic("counter", (count + 1).to_string().as_bytes())
                            },
                        )
                        .unwrap();
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(fs::read_to_string(dir.0.join("counter")).unwrap(), "160");
    }

    #[test]
    fn lock_serializes_processes() {
        const CHILD_PATH: &str = "CREWDESK_TEST_LAN_LOCK_PATH";
        if let Some(path) = std::env::var_os(CHILD_PATH) {
            for _ in 0..20 {
                with_file_lock_timeout(
                    Path::new(&path),
                    std::time::Duration::from_secs(60),
                    |locked| {
                        let count = locked
                            .read_optional("counter", 32)?
                            .map(|b| String::from_utf8(b).unwrap().parse::<u32>().unwrap())
                            .unwrap_or(0);
                        locked.write_atomic("counter", (count + 1).to_string().as_bytes())
                    },
                )
                .unwrap();
            }
            return;
        }
        let dir = TestDir::new();
        let workers: Vec<_> = (0..3)
            .map(|_| {
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "net::devices::tests::lock_serializes_processes",
                        "--nocapture",
                    ])
                    // An explicit child-only path; the test process environment is unchanged.
                    .env(CHILD_PATH, &dir.0)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for worker in workers {
            let output = worker.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        assert_eq!(fs::read_to_string(dir.0.join("counter")).unwrap(), "60");
    }

    #[test]
    fn generated_tokens_and_ids_are_distinct() {
        let mut tokens = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for _ in 0..128 {
            assert!(tokens.insert(new_token().unwrap()));
            assert!(ids.insert(random_hex::<8>().unwrap()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn registry_and_lock_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new();
        let _ = pair(&dir.0, 1000);
        for name in ["devices.json", ".lock"] {
            assert_eq!(
                fs::metadata(dir.0.join(name)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
