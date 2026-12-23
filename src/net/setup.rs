//! Shared, noninteractive LAN setup. Only CLI adapters may prompt or print secrets.
use super::client::{self, LanEndpoint, Machine, MachineKind, RemoteControl, verifier};
use super::{devices, pairing, permissions, proto, server, tls};
use anyhow::{Context, Result, bail, ensure};
use rustls::pki_types::{CertificateDer, pem::PemObject};
use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub device_id: String,
    pub name: String,
    pub created: u64,
    pub last_seen: u64,
    pub last_ip: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub config: server::LanConfig,
    pub fingerprint: Option<String>,
    pub connected: usize,
    pub devices: Vec<Device>,
    pub pairing_active: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub listen: SocketAddr,
    pub fingerprint: String,
    pub hub_name: String,
    pub code: String,
    pub expires_unix: u64,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("listen", &self.listen)
            .field("code", &"[redacted]")
            .field("expires_unix", &self.expires_unix)
            .finish_non_exhaustive()
    }
}

impl Invite {
    /// A live secret: display in the dialog, or copy only on explicit user request.
    pub fn connection_string(&self) -> String {
        format!("lan://{}#{}#{}", self.listen, self.code, self.fingerprint)
    }
}

#[derive(PartialEq, Eq)]
pub struct ParsedInvite {
    pub destination: String,
    pub code: String,
    pub fingerprint: String,
}

impl std::fmt::Debug for ParsedInvite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ParsedInvite([redacted])")
    }
}

/// RFC 1918 only; loopback, link-local, public and unspecified addresses are rejected.
pub fn private_subnet(address: Ipv4Addr) -> Result<String> {
    ensure!(
        address.is_private(),
        "No private IPv4 address found. Connect to a trusted LAN and try again."
    );
    let [a, b, c, _] = address.octets();
    Ok(format!("{a}.{b}.{c}.0/24"))
}

pub fn detect_private_ipv4() -> Result<Ipv4Addr> {
    // UDP connect selects the default route without sending a packet. This ephemeral
    // socket is not a listener; the LAN server always binds the resulting private IP.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .context("Cannot detect the LAN address; connect to a trusted LAN and try again")?;
    socket
        .connect((Ipv4Addr::new(8, 8, 8, 8), 80))
        .context("Cannot detect the LAN address; connect to a trusted LAN and try again")?;
    let IpAddr::V4(address) = socket.local_addr()?.ip() else {
        bail!("No private IPv4 address found. Connect to a trusted LAN and try again.");
    };
    private_subnet(address)?;
    Ok(address)
}

pub fn enable_auto(dir: &Path) -> Result<()> {
    // Detect and reject public routes before touching any on-disk LAN state.
    let address = detect_private_ipv4()?;
    let allow = private_subnet(address)?;
    let mut config = server::load_config(dir)?;
    config.listen = SocketAddr::from((address, 7420));
    config.allow_cidrs = vec![allow];
    config.enabled = true;
    enable(dir, &config)?;
    Ok(())
}

pub fn enable(dir: &Path, config: &server::LanConfig) -> Result<tls::Identity> {
    config.validate()?;
    permissions::ensure_lan_dir(dir)
        .map_err(|error| anyhow::anyhow!("LAN storage permissions: {error}"))?;
    permissions::restrict_private(dir, true)?;
    let identity = tls::ensure_identity_at(dir, config.listen)?;
    server::save_config(dir, config)?;
    drop(crate::client::connect(true, crate::client::lang())?);
    Ok(identity)
}

pub fn disable(dir: &Path) -> Result<()> {
    let mut config = server::load_config(dir)?;
    config.enabled = false;
    server::save_config(dir, &config)
}

pub fn create_invite(dir: &Path) -> Result<Invite> {
    let config = server::load_config(dir)?;
    ensure!(config.enabled, "enable LAN before pairing a device");
    let identity = tls::ensure_identity_at(dir, config.listen)?;
    let pairing = pairing::create_at(dir, server::now())?;
    Ok(Invite {
        listen: config.listen,
        fingerprint: identity.fingerprint,
        hub_name: std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "CrewDesk Hub".into()),
        code: pairing.code,
        expires_unix: pairing.expires_unix,
    })
}

pub fn list_devices(dir: &Path) -> Result<Vec<Device>> {
    Ok(devices::list_at(dir)?
        .into_iter()
        .map(|record| Device {
            device_id: record.device_id,
            name: record.name,
            created: record.created,
            last_seen: record.last_seen,
            last_ip: record.last_ip,
        })
        .collect())
}

pub fn revoke(dir: &Path, id_or_name: &str) -> Result<usize> {
    let count = devices::revoke_at(dir, id_or_name)?;
    ensure!(count > 0, "LAN device not found");
    Ok(count)
}

pub fn status(dir: &Path) -> Result<Status> {
    let config = server::load_config(dir)?;
    let fingerprint = match std::fs::read(dir.join("cert.pem")) {
        Ok(pem) => Some(proto::fingerprint(
            &CertificateDer::from_pem_slice(&pem).context("invalid hub certificate")?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    #[derive(Deserialize)]
    struct Runtime {
        pid: u32,
        connected: usize,
    }
    let connected = match std::fs::read(dir.join("runtime.json")) {
        Ok(bytes) => {
            let runtime: Runtime =
                serde_json::from_slice(&bytes).context("invalid LAN runtime status")?;
            #[cfg(windows)]
            let alive = crate::process_tree::capture(runtime.pid).is_some();
            #[cfg(unix)]
            // SAFETY: signal zero only queries the recorded process; it sends no signal.
            let alive = unsafe { libc::kill(runtime.pid as libc::pid_t, 0) == 0 };
            if config.enabled && alive {
                runtime.connected
            } else {
                0
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    Ok(Status {
        config,
        fingerprint,
        connected,
        devices: list_devices(dir)?,
        pairing_active: pairing::active_at(dir, server::now())?,
    })
}

/// Also used by the CLI, preserving its address validation and error messages.
pub fn parse_destination(destination: &str) -> Result<(LanEndpoint, String)> {
    let address = destination
        .strip_prefix("lan://")
        .context("LAN target must use lan://HOST:PORT")?;
    let (host, port) = if let Some(bracketed) = address.strip_prefix('[') {
        let (host, rest) = bracketed
            .split_once(']')
            .context("invalid bracketed LAN address")?;
        (
            host,
            rest.strip_prefix(':').context("LAN target needs a port")?,
        )
    } else {
        let (host, port) = address
            .rsplit_once(':')
            .context("LAN target needs HOST:PORT")?;
        ensure!(!host.contains(':'), "IPv6 LAN addresses must be bracketed");
        (host, port)
    };
    crate::remote::store::validate_host(host)?;
    let port: u16 = port.parse().context("LAN port must be 1..65535")?;
    ensure!(port != 0, "LAN port must be 1..65535");
    let display = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    Ok((
        LanEndpoint {
            host: host.into(),
            port,
            hub_id: String::new(),
        },
        display,
    ))
}

pub fn parse_invite(text: &str) -> Result<ParsedInvite> {
    // Discard every parser's error chain. Malformed input may itself contain a secret
    // in an unexpected component, and must never be reflected in an error or a log.
    let parse = || -> Result<ParsedInvite> {
        let text = text.trim();
        ensure!(
            text.len() <= 512 && !text.chars().any(char::is_whitespace),
            "invalid invite"
        );
        let mut parts = text.split('#');
        let destination = parts.next().context("missing address")?;
        let code = parts.next().context("missing code")?;
        let fingerprint = parts.next().context("missing fingerprint")?;
        ensure!(parts.next().is_none(), "extra invite component");
        ensure!(
            code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
            "invalid code"
        );
        parse_destination(destination)?;
        verifier::parse_fingerprint(fingerprint)?;
        Ok(ParsedInvite {
            destination: destination.into(),
            code: code.into(),
            fingerprint: fingerprint.into(),
        })
    };
    parse().map_err(|_| {
        anyhow::anyhow!(
            "Invalid LAN connection code. Paste the entire connection string from the hub."
        )
    })
}

/// Open, authorize and pair using the existing TLS/exporter protocol, then save credentials.
/// `authorize` is called after TLS verification, with no connection open, so a person may take
/// longer than the hub's handshake deadline. Pairing then connects again pinned to exactly the
/// fingerprint `authorize` saw. GUI callers always supply a pin and a noninteractive callback.
/// Only the CLI adapter may confirm TOFU or read stdin.
/// The caller must cancel `control` after this returns (including on failure) to
/// release the retained transport; success does not cancel the caller's operation.
/// Once credentials are saved, the caller must finish its catalog commit even if
/// cancellation arrives meanwhile; cancellation is checked only before that write.
pub fn join(
    destination: &str,
    pin: Option<&str>,
    label: Option<&str>,
    control: &RemoteControl,
    authorize: impl FnOnce(&str) -> Result<String>,
) -> Result<Machine> {
    let (endpoint, display) = parse_destination(destination)?;
    if let Some(pin) = pin {
        verifier::parse_fingerprint(pin)?;
    }
    if let Some(label) = label {
        crate::remote::store::validate_label(label)?;
    }
    let fingerprint =
        client::probe_fingerprint(&endpoint, pin, proto::HANDSHAKE_TIMEOUT, control)?;
    let code = authorize(&fingerprint)?;
    ensure!(
        code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
        "pairing code must contain six digits"
    );
    let device_name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| devices::valid_name(s))
        .unwrap_or_else(|| "CrewDesk".into());
    let mut connection = client::open(
        &endpoint,
        Some(&fingerprint),
        proto::HANDSHAKE_TIMEOUT,
        control,
    )?;
    let exporter = connection.reader.exporter(b"crewdesk-pair")?;
    let proof = pairing::proof(&code, &exporter, &device_name);
    let reply = client::hello(
        &mut connection,
        proto::Auth::Pair { device_name, proof },
        None,
    )?;
    let proto::HelloResult::Accepted {
        issued: Some(issued),
    } = reply.result
    else {
        bail!("pairing response did not issue credentials");
    };
    let machine = Machine {
        id: "m1".into(),
        label: label.map_or_else(|| hub_label(&reply.hub_name), str::to_owned),
        destination: display,
        binary: String::new(),
        socket: None,
        ssh_config: None,
        enabled: true,
        kind: MachineKind::Lan,
        lan: Some(LanEndpoint {
            hub_id: reply.hub_id.clone(),
            ..endpoint
        }),
    };
    machine.validate()?;
    ensure!(!control.is_cancelled(), "pairing cancelled");
    save_join_credentials_at(
        &super::paths::lan_dir()?,
        &reply.hub_id,
        client::store::Credentials {
            fingerprint: connection.fingerprint,
            device_id: issued.device_id,
            token: issued.token,
        },
    )?;
    Ok(machine)
}

/// Shared post-handshake commit, also used by tests without opening a TLS socket.
pub(crate) fn save_join_credentials_at(
    dir: &Path,
    hub: &str,
    credentials: client::store::Credentials,
) -> Result<()> {
    // The hub id is not certificate-bound. Reject before save_at or a catalog
    // commit; storage/validation errors must not be mistaken for an absent hub.
    if let Some(existing) = client::store::find_at(dir, hub)?
        && existing.fingerprint != credentials.fingerprint
    {
        return Err(client::store::HubCertificateChanged.into());
    }
    client::store::save_at(dir, hub, credentials)
}

fn hub_label(name: &str) -> String {
    // Leave room for the uniqueness suffix, including multi-byte hub names.
    let mut label = String::new();
    for c in name.trim().chars().filter(|c| !c.is_control()) {
        if label.len() + c.len_utf8() > 140 {
            break;
        }
        label.push(c);
    }
    label = label.trim().to_owned();
    if label.is_empty() {
        label = "CrewDesk Hub".into();
    }
    if crate::remote::store::validate_label(&label).is_err() {
        label.push_str(" Hub");
    }
    label
}

#[cfg(windows)]
pub fn firewall_arguments(port: u16) -> Result<String> {
    let executable = crate::brand::cli_executable()?.display().to_string();
    let executable = if let Some(unc) = executable.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        executable
            .strip_prefix(r"\\?\")
            .unwrap_or(&executable)
            .to_owned()
    };
    ensure!(
        !executable.contains('"') && !executable.chars().any(char::is_control),
        "invalid hub executable path"
    );
    Ok(format!(
        "advfirewall firewall add rule name=\"CrewDesk Hub\" dir=in action=allow program=\"{executable}\" profile=private protocol=TCP localport={port}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_invite_accepts_full_pin_and_leading_zero_code() {
        for address in ["192.168.1.12:7420", "hub.local:7420", "[fd00::1]:7420"] {
            let text = format!("lan://{address}#012345#sha256:{}", "ab".repeat(32));
            let invite = parse_invite(&text).unwrap();
            assert_eq!(invite.destination, format!("lan://{address}"));
            assert_eq!(invite.code, "012345");
            assert!(verifier::parse_fingerprint(&invite.fingerprint).is_ok());
            assert!(!format!("{invite:?}").contains("012345"));
        }
    }

    #[test]
    fn parse_invite_rejects_malformed_input_without_echoing_secrets() {
        let pin = format!("sha256:{}", "ab".repeat(32));
        for text in [
            "".into(),
            format!("http://192.168.1.2:7420#123456#{pin}"),
            format!("lan://192.168.1.2#123456#{pin}"),
            format!("lan://192.168.1.2:0#123456#{pin}"),
            format!("lan://192.168.1.2:65536#123456#{pin}"),
            format!("lan://user@hub:7420#123456#{pin}"),
            format!("lan://fd00::1:7420#123456#{pin}"),
            format!("lan://hub:7420#12345#{pin}"),
            format!("lan://hub:7420#12345x#{pin}"),
            format!("lan://hub:7420#１２３４５６#{pin}"),
            "lan://hub:7420#123456#sha256:ab".into(),
            format!("lan://hub:7420#123456#sha256:{}", "AB".repeat(32)),
            format!("lan://hub:7420#123456#{pin}#extra"),
            format!("lan://hu\nb:7420#123456#{pin}"),
            format!("lan://{}:7420#123456#{pin}", "a".repeat(600)),
        ] {
            let error = format!("{:#}", parse_invite(&text).unwrap_err());
            assert!(!error.contains("123456"));
            assert!(!error.contains(&pin));
            assert!(!error.contains("lan://"));
        }
    }

    #[test]
    fn private_address_check_derives_only_rfc1918_slash24() {
        for (ip, subnet) in [
            ([10, 0, 1, 2], "10.0.1.0/24"),
            ([172, 16, 3, 4], "172.16.3.0/24"),
            ([172, 31, 255, 254], "172.31.255.0/24"),
            ([192, 168, 9, 8], "192.168.9.0/24"),
        ] {
            assert_eq!(private_subnet(Ipv4Addr::from(ip)).unwrap(), subnet);
        }
        for ip in [
            [0, 0, 0, 0],
            [127, 0, 0, 1],
            [8, 8, 8, 8],
            [172, 15, 255, 255],
            [172, 32, 0, 1],
            [192, 169, 0, 1],
            [169, 254, 1, 2],
            [100, 64, 0, 1],
            [255, 255, 255, 255],
        ] {
            assert!(private_subnet(Ipv4Addr::from(ip)).is_err());
        }
    }

    #[test]
    fn generated_invite_round_trips_the_entire_secret_and_pin() {
        let invite = Invite {
            listen: SocketAddr::from(([192, 168, 1, 12], 7420)),
            fingerprint: format!("sha256:{}", "ab".repeat(32)),
            hub_name: "hub".into(),
            code: "012345".into(),
            expires_unix: 300,
        };
        let text = invite.connection_string();
        let parsed = parse_invite(&format!("  {text}\r\n")).unwrap();
        assert_eq!(parsed.destination, "lan://192.168.1.12:7420");
        assert_eq!(parsed.code, invite.code);
        assert_eq!(parsed.fingerprint, invite.fingerprint);
        assert!(!format!("{invite:?}").contains("012345"));
    }

    #[test]
    fn cancelled_join_never_reaches_authorization_or_network() {
        let control = RemoteControl::default();
        control.cancel();
        let pin = format!("sha256:{}", "ab".repeat(32));
        let result = join(
            "lan://192.168.1.12:7420",
            Some(&pin),
            None,
            &control,
            |_| panic!("cancelled pairing must not request a code"),
        );
        assert!(result.is_err());
        assert!(control.is_cancelled());
    }

    #[test]
    fn hub_names_become_valid_labels_with_space_for_uniqueness() {
        for name in ["local", "m1", "  hub  ", "", &"區".repeat(64)] {
            let label = hub_label(name);
            crate::remote::store::validate_label(&label).unwrap();
            assert!(label.len() <= 144);
        }
    }
}
