//! Serialized LAN state and the hub's hash-only device registry.

mod auth;
mod lock;
mod records;
mod token;

#[cfg(test)]
use super::proto::RejectCode;
#[cfg(test)]
use std::fs;

pub(super) use auth::{AuthRejection, authenticate_for_server_at, verify_at};
pub use auth::{Authenticated, authenticate_at};
pub(crate) use lock::with_profile_lock;
pub use lock::{LockedLan, with_lan_lock};
pub use records::{DeviceRecord, list_at, revoke_at};
pub(crate) use token::{decode_hex, hex, random_hex, valid_name};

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
    use crate::net::proto::{Auth, Issued};
    use lock::with_file_lock_timeout;
    use records::MAX_DEVICES_BYTES;
    use std::fs::OpenOptions;
    use std::path::Path;
    use token::new_token;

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
