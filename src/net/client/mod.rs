//! Direct LAN API transport, shared by CLI requests and the local GUI relay.
pub mod pair;
pub mod relay;
pub mod store;
pub mod verifier;

use super::{duplex, proto, tls};
pub use crate::api::Request;
pub use crate::remote::store::{LanEndpoint, Machine, MachineKind};
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

#[cfg(test)]
mod security_tests {
    use super::*;
    #[test]
    fn security_client_refuses_tls12_only_hubs() {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS12])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
        )
        .unwrap();
        config.alpn_protocols = vec![tls::ALPN.to_vec()];
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut conn = rustls::ServerConnection::new(Arc::new(config)).unwrap();
            let _ = conn.complete_io(&mut tcp);
        });
        let result = open(
            &LanEndpoint {
                host: "127.0.0.1".into(),
                port: address.port(),
                hub_id: "0".repeat(32),
            },
            None,
            Duration::from_secs(2),
            &RemoteControl::default(),
        );
        assert!(result.is_err(), "client accepted TLS1.2");
        worker.join().unwrap();
    }
}

#[derive(Default)]
struct ControlState {
    tcp: Option<Arc<TcpStream>>,
    tls: Option<duplex::TlsWriter>,
    children: Vec<Weak<ControlInner>>,
}
#[derive(Default)]
struct ControlInner {
    cancelled: AtomicBool,
    state: Mutex<ControlState>,
}
/// A shared dashboard budget can cancel several independent in-flight requests.
#[derive(Clone, Default)]
pub struct RemoteControl(Arc<ControlInner>);

impl RemoteControl {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        let children = {
            let state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(writer) = &state.tls {
                writer.shutdown();
            }
            if let Some(tcp) = &state.tcp {
                let _ = tcp.shutdown(Shutdown::Both);
                #[cfg(windows)]
                {
                    use std::os::windows::io::AsRawSocket;
                    // SAFETY: this is the retained original socket used by complete_io.
                    unsafe {
                        windows_sys::Win32::System::IO::CancelIoEx(
                            tcp.as_raw_socket() as windows_sys::Win32::Foundation::HANDLE,
                            std::ptr::null(),
                        );
                    }
                }
            }
            state
                .children
                .iter()
                .filter_map(Weak::upgrade)
                .collect::<Vec<_>>()
        };
        for child in children {
            Self(child).cancel();
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    fn attach(&self, child: &Self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.children.retain(|c| c.strong_count() > 0);
        state.children.push(Arc::downgrade(&child.0));
        if self.is_cancelled() {
            child.cancel();
        }
    }
    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            bail!("transport cancelled");
        }
        Ok(())
    }
}

pub(crate) struct Connection {
    pub reader: duplex::TlsReader,
    pub writer: duplex::TlsWriter,
    pub tcp: Arc<TcpStream>,
    pub fingerprint: String,
}

pub(crate) fn open(
    endpoint: &LanEndpoint,
    pin: Option<&str>,
    timeout: Duration,
    control: &RemoteControl,
) -> Result<Connection> {
    let deadline = Instant::now() + timeout;
    control.check()?;
    let addresses = (endpoint.host.as_str(), endpoint.port)
        .to_socket_addrs()
        .context("resolve LAN hub")?;
    let mut last = None;
    let mut connected = None;
    for address in addresses {
        control.check()?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("LAN connection timed out");
        }
        match TcpStream::connect_timeout(&address, remaining) {
            Ok(tcp) => {
                connected = Some(tcp);
                break;
            }
            Err(error) => last = Some(error),
        }
    }
    let tcp = Arc::new(connected.with_context(|| {
        format!(
            "connect LAN hub: {}",
            last.map_or_else(|| "no address".into(), |e| e.to_string())
        )
    })?);
    tcp.set_nodelay(true)?;
    let handshake = deadline
        .saturating_duration_since(Instant::now())
        .min(proto::HANDSHAKE_TIMEOUT);
    if handshake.is_zero() {
        bail!("LAN connection timed out");
    }
    tcp.set_read_timeout(Some(handshake))?;
    tcp.set_write_timeout(Some(handshake))?;
    control
        .0
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tcp = Some(tcp.clone());
    control.check()?;
    let verifier = Arc::new(verifier::PinVerifier::new(pin)?);
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])?
    .dangerous()
    .with_custom_certificate_verifier(verifier.clone())
    .with_no_client_auth();
    config.alpn_protocols = vec![tls::ALPN.to_vec()];
    let server_name = rustls::pki_types::ServerName::try_from(endpoint.host.clone())
        .context("invalid LAN hub hostname")?;
    let mut conn = rustls::ClientConnection::new(Arc::new(config), server_name)?;
    while conn.is_handshaking() {
        control.check()?;
        conn.complete_io(&mut &*tcp)
            .map_err(|error| anyhow::anyhow!("LAN TLS handshake failed: {error}"))?;
    }
    if conn.alpn_protocol() != Some(tls::ALPN) {
        bail!("LAN TLS ALPN mismatch");
    }
    let fingerprint = verifier
        .observed()
        .context("LAN hub did not supply a certificate")?;
    let (reader, writer) = duplex::split(rustls::Connection::Client(conn), tcp.try_clone()?);
    control
        .0
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tls = Some(writer.clone());
    control.check()?;
    Ok(Connection {
        reader,
        writer,
        tcp,
        fingerprint,
    })
}

/// The hub's certificate fingerprint, over a connection that is closed again at once. The hub
/// gives an unauthenticated connection only seconds, so nobody is asked anything while one is
/// open: check this, then [`open`] again pinned to it.
pub(crate) fn probe_fingerprint(
    endpoint: &LanEndpoint,
    pin: Option<&str>,
    timeout: Duration,
    control: &RemoteControl,
) -> Result<String> {
    let connection = open(endpoint, pin, timeout, control)?;
    connection.writer.shutdown();
    let _ = connection.tcp.shutdown(Shutdown::Both);
    Ok(connection.fingerprint)
}

pub(crate) fn hello(
    connection: &mut Connection,
    auth: proto::Auth,
    expected_hub: Option<&str>,
) -> Result<proto::ServerHello> {
    proto::write_msg(
        &mut connection.writer,
        &proto::ClientHello {
            proto: proto::NET_PROTO,
            client_name: "CrewDesk".into(),
            auth,
        },
    )?;
    connection.writer.flush()?;
    let reply: proto::ServerHello =
        proto::read_limited(&mut connection.reader, proto::MAX_HANDSHAKE_BYTES)
            .context("read LAN authentication reply")?;
    if reply.proto != proto::NET_PROTO
        || super::devices::decode_hex::<16>(&reply.hub_id).is_none()
        || !super::devices::valid_name(&reply.hub_name)
        || reply.caps.len() > 64
        || reply
            .caps
            .iter()
            .any(|s| s.len() > 64 || s.chars().any(char::is_control))
    {
        bail!("invalid LAN hub hello");
    }
    if expected_hub.is_some_and(|id| id != reply.hub_id) {
        bail!("LAN hub identity changed; pair again");
    }
    if let proto::HelloResult::Rejected { code } = reply.result {
        bail!("LAN authentication rejected: {code:?}");
    }
    Ok(reply)
}

pub(crate) fn authenticated_at(
    machine: &Machine,
    dir: &std::path::Path,
    timeout: Duration,
    control: &RemoteControl,
) -> Result<Connection> {
    machine.validate()?;
    if machine.kind != MachineKind::Lan || !machine.enabled {
        bail!("LAN machine is disabled or invalid");
    }
    let endpoint = machine.lan.as_ref().context("LAN endpoint missing")?;
    let credentials = store::get_at(dir, &endpoint.hub_id)?;
    let mut connection = open(endpoint, Some(&credentials.fingerprint), timeout, control)?;
    hello(
        &mut connection,
        proto::Auth::Token {
            device_id: credentials.device_id,
            token: credentials.token,
        },
        Some(&endpoint.hub_id),
    )?;
    Ok(connection)
}

pub fn remote(
    machine: &Machine,
    request: &crate::api::Request,
    timeout: Duration,
    control: Option<&RemoteControl>,
) -> Result<serde_json::Value> {
    remote_at(
        &super::paths::lan_dir()?,
        machine,
        request,
        timeout,
        control,
    )
}

/// Explicit client directory for isolated callers and loopback tests.
pub fn remote_at(
    dir: &std::path::Path,
    machine: &Machine,
    request: &crate::api::Request,
    timeout: Duration,
    control: Option<&RemoteControl>,
) -> Result<serde_json::Value> {
    let local = RemoteControl::default();
    if let Some(parent) = control {
        parent.attach(&local);
    }
    local.check()?;
    let machine = machine.clone();
    let request = request.clone();
    let dir = dir.to_path_buf();
    let worker_control = local.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("crewdesk-lan-api".into())
        .spawn(move || {
            let result = (|| -> Result<serde_json::Value> {
                let deadline = Instant::now() + timeout;
                let mut connection = authenticated_at(&machine, &dir, timeout, &worker_control)?;
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    bail!("LAN request timed out");
                }
                connection.tcp.set_read_timeout(Some(remaining))?;
                connection.tcp.set_write_timeout(Some(remaining))?;
                let check = request.clone();
                let message = crate::proto::ClientMsg::Hello(crate::proto::Command::Api(request));
                let bytes = serde_json::to_vec(&message)?;
                if bytes.len() > 1024 * 1024 {
                    bail!("remote request exceeds 1 MiB");
                }
                proto::write_msg(&mut connection.writer, &message)?;
                let reply: crate::proto::ServerMsg =
                    proto::read_limited(&mut connection.reader, 4 * 1024 * 1024)
                        .context("read LAN API reply")?;
                match reply {
                    crate::proto::ServerMsg::Api(Ok(crate::api::Reply::Json(value))) => {
                        // An older remote hub drops an unknown `account` field.
                        if let Err(error) = crate::account::verify_created(&check, &value) {
                            bail!("remote API error: {}", serde_json::to_value(error)?);
                        }
                        Ok(value)
                    }
                    crate::proto::ServerMsg::Api(Ok(crate::api::Reply::Text(value))) => {
                        Ok(value.into())
                    }
                    crate::proto::ServerMsg::Api(Err(error)) => {
                        bail!("remote API error: {}", serde_json::to_value(error)?)
                    }
                    crate::proto::ServerMsg::Error(error) => bail!("remote API error: {error}"),
                    _ => bail!("unexpected LAN API response"),
                }
            })();
            let _ = tx.send(result);
            worker_control.cancel();
        })?;
    let deadline = Instant::now() + timeout;
    loop {
        if control.is_some_and(RemoteControl::is_cancelled) {
            local.cancel();
            bail!("transport cancelled");
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            local.cancel();
            bail!(
                "transport timed out after {} ms; a remote mutation may have completed, so it was not retried",
                timeout.as_millis()
            );
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(20))) {
            Ok(result) => {
                if control.is_some_and(RemoteControl::is_cancelled) {
                    bail!("transport cancelled");
                }
                return result;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("LAN request worker stopped"),
        }
    }
}
