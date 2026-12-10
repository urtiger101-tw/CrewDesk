//! A stable self-signed P-256 hub identity, generated only on first enable.

use super::devices::{decode_hex, random_hex, with_lan_lock};
use anyhow::{Context, Result, anyhow, bail};
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_ECDSA_P256_SHA256};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const ALPN: &[u8] = b"crewdesk-hub/1";

pub struct Identity {
    pub hub_id: String,
    pub fingerprint: String,
    pub config: Arc<ServerConfig>,
}

pub fn ensure_identity_at(dir: &Path, listen: SocketAddr) -> Result<Identity> {
    with_lan_lock(dir, |locked| {
        let id = locked.read_optional("hub-id", 128)?;
        let cert = locked.read_optional("cert.pem", 64 * 1024)?;
        let key = locked.read_optional("key.pem", 64 * 1024)?;
        let (hub_id, cert, key) = match (id, cert, key) {
            (Some(id), Some(cert), Some(key)) => {
                let id = String::from_utf8(id)
                    .map_err(|_| anyhow!("invalid hub-id; original preserved"))?;
                let id = id.trim().to_owned();
                if decode_hex::<16>(&id).is_none() {
                    bail!("invalid hub-id; original preserved");
                }
                (id, cert, key)
            }
            (None, None, None) => {
                let hub_id = random_hex::<16>()?;
                // Peers pin the certificate fingerprint and ignore SAN names, so an
                // unusable hostname falls back to a generic name instead of failing.
                let hostname = std::process::Command::new("hostname")
                    .output()
                    .ok()
                    .filter(|output| output.status.success())
                    .and_then(|output| cert_hostname(&output.stdout));
                let mut names = vec!["localhost".to_owned()];
                if let Some(hostname) = &hostname {
                    names.push(hostname.clone());
                }
                names.push(listen.ip().to_string());
                let mut params = CertificateParams::new(names)?;
                let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)?;
                let now = rcgen::date_time_ymd(1970, 1, 1) + Duration::from_secs(elapsed.as_secs());
                params.not_before = now;
                params.not_after = match now.replace_year(now.year() + 10) {
                    Ok(later) => later,
                    Err(_) => now.replace_day(28)?.replace_year(now.year() + 10)?,
                };
                params.distinguished_name.push(
                    DnType::CommonName,
                    hostname.as_deref().unwrap_or("crewdesk-hub"),
                );
                let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
                let cert = params.self_signed(&key)?.pem().into_bytes();
                let key = key.serialize_pem().into_bytes();
                // A partial identity fails closed on the next invocation.
                locked.write_atomic("key.pem", &key)?;
                locked.write_atomic("cert.pem", &cert)?;
                locked.write_atomic("hub-id", format!("{hub_id}\n").as_bytes())?;
                (hub_id, cert, key)
            }
            _ => bail!("incomplete LAN identity; existing files preserved"),
        };
        let certificate =
            CertificateDer::from_pem_slice(&cert).context("invalid hub certificate")?;
        let key =
            PrivateKeyDer::from_pem_slice(&key).map_err(|_| anyhow!("invalid hub private key"))?;
        let fingerprint = super::proto::fingerprint(certificate.as_ref());
        let mut config =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .with_no_client_auth()
                .with_single_cert(vec![certificate], key)?;
        config.alpn_protocols = vec![ALPN.to_vec()];
        Ok(Identity {
            hub_id,
            fingerprint,
            config: Arc::new(config),
        })
    })
}

/// A hostname usable as a certificate DNS name, or `None`.
fn cert_hostname(raw: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(raw).ok()?.trim();
    (!name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'))
    .then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::devices::TestDir;
    use std::fs;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// System hostname output with whitespace embedded in the name, or
        /// non-ASCII bytes, cannot become the certificate's DNS name (fd2afb0).
        #[test]
        fn prop_tls_cert_hostname_omits_unsupported_system_names(
            part in "[a-z0-9]{1,28}",
            bad in prop::sample::select(vec![' ', '/', '主', '\0', '\t']),
        ) {
            let expected = format!("{part}.lan");
            let valid = format!("  {expected}\r\n");
            let invalid = format!("{part}{bad}test");
            prop_assert_eq!(cert_hostname(valid.as_bytes()), Some(expected));
            prop_assert_eq!(cert_hostname(invalid.as_bytes()), None);
        }
    }

    #[test]
    fn cert_hostname_rejects_non_dns_names() {
        assert_eq!(
            cert_hostname(b" host-1.lan\r\n").as_deref(),
            Some("host-1.lan")
        );
        assert_eq!(cert_hostname(b""), None);
        assert_eq!(cert_hostname(b"  \n"), None);
        assert_eq!(cert_hostname(&[0xff, 0xfe]), None);
        assert_eq!(cert_hostname("主機".as_bytes()), None);
        assert_eq!(cert_hostname(b"my host"), None);
        assert_eq!(cert_hostname("a".repeat(254).as_bytes()), None);
        assert!(cert_hostname("a".repeat(253).as_bytes()).is_some());
    }

    #[test]
    fn identity_is_stable_with_expected_fingerprint_and_alpn() {
        let dir = TestDir::new();
        let first = ensure_identity_at(&dir.0, "127.0.0.1:7420".parse().unwrap()).unwrap();
        let second = ensure_identity_at(&dir.0, "127.0.0.2:7420".parse().unwrap()).unwrap();
        assert_eq!(first.hub_id.len(), 32);
        assert_eq!(first.hub_id, second.hub_id);
        assert_eq!(first.fingerprint, second.fingerprint);
        assert_eq!(first.fingerprint.len(), 71);
        assert_eq!(first.config.alpn_protocols, vec![ALPN.to_vec()]);
        let der = CertificateDer::from_pem_file(dir.0.join("cert.pem")).unwrap();
        assert_eq!(
            first.fingerprint,
            crate::net::proto::fingerprint(der.as_ref())
        );
        // DER OID prime256v1 and the subjectAltName DNS/IP encodings.
        assert!(
            der.windows(10)
                .any(|w| w == [0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07])
        );
        assert!(der.windows(11).any(|w| w == b"\x82\x09localhost"));
        assert!(der.windows(6).any(|w| w == [0x87, 0x04, 127, 0, 0, 1]));
        let hostname = std::process::Command::new("hostname").output().unwrap();
        let hostname = String::from_utf8(hostname.stdout).unwrap();
        assert!(
            der.windows(hostname.trim().len())
                .any(|w| w == hostname.trim().as_bytes())
        );
        // X.509 UTC times are YYMMDDhhmmssZ for years 1950..2049.
        let times: Vec<_> = der
            .windows(15)
            .filter(|w| {
                w[0] == 0x17
                    && w[1] == 13
                    && w[2..14].iter().all(u8::is_ascii_digit)
                    && w[14] == b'Z'
            })
            .collect();
        assert_eq!(times.len(), 2);
        let year = |time: &[u8]| (time[2] - b'0') as i32 * 10 + (time[3] - b'0') as i32;
        assert_eq!((year(times[1]) - year(times[0]) + 100) % 100, 10);
        assert!(
            fs::read_to_string(dir.0.join("key.pem"))
                .unwrap()
                .contains("BEGIN PRIVATE KEY")
        );
    }

    #[test]
    fn distinct_homes_receive_distinct_identity() {
        let a = TestDir::new();
        let b = TestDir::new();
        let a = ensure_identity_at(&a.0, "127.0.0.1:7420".parse().unwrap()).unwrap();
        let b = ensure_identity_at(&b.0, "127.0.0.1:7420".parse().unwrap()).unwrap();
        assert_ne!(a.hub_id, b.hub_id);
        assert_ne!(a.fingerprint, b.fingerprint);
    }

    #[test]
    fn incomplete_or_invalid_identity_is_preserved() {
        let dir = TestDir::new();
        fs::write(dir.0.join("key.pem"), b"invalid-secret").unwrap();
        assert!(ensure_identity_at(&dir.0, "127.0.0.1:7420".parse().unwrap()).is_err());
        assert_eq!(fs::read(dir.0.join("key.pem")).unwrap(), b"invalid-secret");
        assert!(!dir.0.join("hub-id").exists());
    }

    #[cfg(unix)]
    #[test]
    fn identity_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new();
        ensure_identity_at(&dir.0, "127.0.0.1:7420".parse().unwrap()).unwrap();
        for name in ["hub-id", "cert.pem", "key.pem", ".lock"] {
            assert_eq!(
                fs::metadata(dir.0.join(name)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
