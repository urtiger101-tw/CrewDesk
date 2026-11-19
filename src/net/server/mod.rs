//! File-controlled TLS listener and authenticated transparent local-socket bridge.
use super::devices::{self, with_lan_lock};
use super::duplex::{self, TlsWriter};
use super::limits::{Cidr, Limits};
use super::proto::{self, Auth, ClientHello, HelloResult, RejectCode, ServerHello};
use super::{pairing, tls};
use anyhow::{Context, Result, ensure};
use interprocess::local_socket::Stream;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod ingress;

const WATCH_INTERVAL: Duration = Duration::from_millis(50);
const RELOAD_INTERVAL: Duration = Duration::from_secs(1);
const IPC_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct LanConfig {
    pub enabled: bool,
    pub listen: SocketAddr,
    pub allow_cidrs: Vec<String>,
    pub max_conns: usize,
}

impl Default for LanConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen: SocketAddr::from(([127, 0, 0, 1], 7420)),
            allow_cidrs: super::limits::default_cidrs(),
            max_conns: 32,
        }
    }
}

#[derive(Clone)]
struct ValidatedConfig {
    config: LanConfig,
    cidrs: Vec<Cidr>,
}

impl LanConfig {
    pub fn validate(&self) -> Result<()> {
        self.clone().validated().map(|_| ())
    }

    fn validated(self) -> Result<ValidatedConfig> {
        ensure!(self.listen.port() != 0, "LAN listen port must not be zero");
        ensure!(self.max_conns > 0, "LAN max_conns must be positive");
        ensure!(
            !self.allow_cidrs.is_empty(),
            "LAN allow_cidrs must not be empty"
        );
        let cidrs = self
            .allow_cidrs
            .iter()
            .map(|cidr| cidr.parse())
            .collect::<Result<_>>()?;
        Ok(ValidatedConfig {
            config: self,
            cidrs,
        })
    }
}

fn read_config(dir: &Path) -> Result<ValidatedConfig> {
    if !dir.join("lan.toml").try_exists()? {
        return LanConfig::default().validated();
    }
    with_lan_lock(dir, |locked| {
        let config = match locked.read_optional("lan.toml", 64 * 1024)? {
            Some(bytes) => toml::from_str(std::str::from_utf8(&bytes)?)?,
            None => LanConfig::default(),
        };
        config.validated()
    })
}

pub fn load_config(dir: &Path) -> Result<LanConfig> {
    Ok(read_config(dir)?.config)
}

pub fn save_config(dir: &Path, config: &LanConfig) -> Result<()> {
    config.validate()?;
    let bytes = toml::to_string(config)?;
    with_lan_lock(dir, |locked| {
        locked.write_atomic("lan.toml", bytes.as_bytes())
    })
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .unwrap_or(0)
}

#[derive(Default)]
struct ConnectionState {
    writer: Option<TlsWriter>,
    local: Option<Arc<Stream>>,
    device_id: Option<String>,
}

struct Control {
    tcp: Arc<TcpStream>,
    ip: IpAddr,
    deadline: Instant,
    state: Mutex<ConnectionState>,
    kill: AtomicBool,
    ready: AtomicBool,
    authenticated: AtomicBool,
    done: AtomicBool,
}

impl Control {
    fn shutdown(&self) {
        self.kill.store(true, Ordering::Release);
        // Winsock shutdown does not cancel a pending recv. Cancellation must use
        // the original socket handle being read, rather than a try_clone handle.
        let _ = self.tcp.shutdown(Shutdown::Both);
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            // SAFETY: the retained Arc owns the same socket used by the handshake
            // worker; CancelIoEx cancels I/O without closing or transferring it.
            unsafe {
                windows_sys::Win32::System::IO::CancelIoEx(
                    self.tcp.as_raw_socket() as usize as _,
                    std::ptr::null(),
                );
            }
        }
        let (writer, local) = {
            let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            (state.writer.clone(), state.local.clone())
        };
        if let Some(writer) = writer {
            writer.shutdown();
        }
        if let Some(local) = local {
            cancel_local(&local);
        }
    }
}

#[cfg(windows)]
fn cancel_local(stream: &Stream) {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    let Stream::NamedPipe(pipe) = stream;
    // SAFETY: the registry retains the connection Arc while its borrowed handle is cancelled.
    unsafe {
        windows_sys::Win32::System::IO::CancelIoEx(
            pipe.as_handle().as_raw_handle(),
            std::ptr::null(),
        );
    }
}

#[cfg(unix)]
fn cancel_local(stream: &Stream) {
    use std::os::fd::{AsFd, AsRawFd};
    let Stream::UdSocket(socket) = stream;
    // SAFETY: the retained stream owns this live descriptor; shutdown does not close it.
    unsafe {
        libc::shutdown(socket.as_fd().as_raw_fd(), libc::SHUT_RDWR);
    }
}

struct Active {
    control: Arc<Control>,
    worker: JoinHandle<()>,
}

pub struct ServerHandle {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

pub fn start(local_base: String) -> Option<ServerHandle> {
    let result = super::paths::lan_dir().and_then(|dir| start_at(dir, local_base));
    match result {
        Ok(handle) => Some(handle),
        Err(_) => {
            crate::log!("LAN watcher could not start");
            None
        }
    }
}

pub fn start_at(dir: PathBuf, local_base: String) -> Result<ServerHandle> {
    crate::ipc::validate_base_name(&local_base)?;
    let stop = Arc::new(AtomicBool::new(false));
    let watcher_stop = stop.clone();
    let worker = thread::Builder::new()
        .name("crewdesk-lan-watch".into())
        .spawn(move || {
            watch(dir, local_base, watcher_stop);
        })?;
    Ok(ServerHandle {
        stop,
        worker: Some(worker),
    })
}

fn write_runtime(dir: &Path, connected: usize) -> Result<()> {
    let bytes =
        serde_json::to_vec(&serde_json::json!({"pid":std::process::id(),"connected":connected}))?;
    with_lan_lock(dir, |locked| {
        if locked.read_optional("runtime.json", 4096)?.as_deref() != Some(bytes.as_slice()) {
            locked.write_atomic("runtime.json", &bytes)?;
        }
        Ok(())
    })
}

/// Expires a stale pairing code without ever failing the reload: a malformed
/// `pairing.json` must not tear the listener down. Logs only when the error changes.
fn expire_pairing(dir: &Path, now: u64, last_error: &mut Option<String>) {
    match pairing::expire_at(dir, now) {
        Ok(()) => *last_error = None,
        Err(error) => {
            let text = format!("{error:#}");
            if last_error.as_deref() != Some(text.as_str()) {
                crate::log!("LAN pairing expiry skipped: {text}");
                *last_error = Some(text);
            }
        }
    }
}

fn watch(dir: PathBuf, local_base: String, stop: Arc<AtomicBool>) {
    let limits = Arc::new(Mutex::new(Limits::new(32)));
    let mut active = Vec::<Active>::new();
    let mut listener: Option<TcpListener> = None;
    let mut identity = None;
    let mut current: Option<ValidatedConfig> = None;
    let mut config_stamp = None;
    let mut runtime_connected = None;
    let mut pairing_error: Option<String> = None;
    let mut reload_at = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if Instant::now() >= reload_at {
            // Snapshot registered devices before reading disk. An authentication completing
            // during the read is checked on the next tick, avoiding a stale-snapshot revoke.
            let registered: Vec<_> = active
                .iter()
                .map(|entry| {
                    let state = entry
                        .control
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    (entry.control.clone(), state.device_id.clone())
                })
                .collect();
            let loaded = (|| -> Result<_> {
                let stamp = match std::fs::metadata(dir.join("lan.toml")) {
                    Ok(metadata) => Some((metadata.modified()?, metadata.len())),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                let config = match &current {
                    Some(config) if stamp == config_stamp => config.clone(),
                    _ => read_config(&dir)?,
                };
                config_stamp = stamp;
                let devices = if config.config.enabled {
                    let devices = devices::list_at(&dir)?;
                    expire_pairing(&dir, now(), &mut pairing_error);
                    devices
                } else {
                    Vec::new()
                };
                Ok((
                    config,
                    devices
                        .into_iter()
                        .map(|device| device.device_id)
                        .collect::<HashSet<_>>(),
                ))
            })();
            match loaded {
                Ok((config, devices)) => {
                    let changed_address = current
                        .as_ref()
                        .is_some_and(|old| old.config.listen != config.config.listen);
                    if !config.config.enabled || changed_address {
                        listener = None;
                        identity = None;
                        for entry in &active {
                            entry.control.shutdown();
                        }
                    }
                    for (control, device) in registered {
                        if device.as_ref().is_some_and(|id| !devices.contains(id))
                            || !config.cidrs.iter().any(|cidr| cidr.contains(control.ip))
                        {
                            control.shutdown();
                        }
                    }
                    limits
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .set_max_conns(config.config.max_conns);
                    if config.config.enabled && listener.is_none() {
                        let opened =
                            tls::ensure_identity_at(&dir, config.config.listen).and_then(|id| {
                                let listener = TcpListener::bind(config.config.listen)?;
                                listener.set_nonblocking(true)?;
                                Ok((Arc::new(id), listener))
                            });
                        match opened {
                            Ok((id, opened)) => {
                                identity = Some(id);
                                listener = Some(opened);
                            }
                            Err(error) => {
                                crate::log!("LAN listener unavailable: {error}");
                            }
                        }
                    }
                    current = Some(config);
                }
                Err(error) => {
                    listener = None;
                    identity = None;
                    current = None;
                    for entry in &active {
                        entry.control.shutdown();
                    }
                    crate::log!("LAN configuration unavailable; connections closed: {error}");
                }
            }
            let connected = active
                .iter()
                .filter(|entry| {
                    entry.control.ready.load(Ordering::Acquire)
                        && !entry.control.kill.load(Ordering::Acquire)
                        && !entry.control.done.load(Ordering::Acquire)
                })
                .count();
            if (current.as_ref().is_some_and(|config| config.config.enabled)
                || runtime_connected.is_some())
                && runtime_connected != Some(connected)
            {
                if write_runtime(&dir, connected).is_err() {
                    crate::log!("LAN runtime status unavailable");
                } else {
                    runtime_connected = Some(connected);
                }
            }
            reload_at = Instant::now() + RELOAD_INTERVAL;
        }
        for entry in &active {
            if entry.control.kill.load(Ordering::Acquire)
                || (!entry.control.ready.load(Ordering::Acquire)
                    && Instant::now() >= entry.control.deadline)
            {
                // Repeat cancellation until workers finish: CancelIoEx can run just before
                // a worker begins its next read, exactly as in the desktop backend.
                entry.control.shutdown();
            }
        }
        let mut index = 0;
        while index < active.len() {
            if active[index].control.done.load(Ordering::Acquire) {
                let _ = active.swap_remove(index).worker.join();
            } else {
                index += 1;
            }
        }
        if let (Some(listener), Some(identity), Some(config)) = (&listener, &identity, &current) {
            // Bound an accept batch so a flood cannot starve revocation or the deadline check.
            for _ in 0..32 {
                let (tcp, peer) = match listener.accept() {
                    Ok(peer) => peer,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        crate::log!("LAN accept failed");
                        break;
                    }
                };
                if !config.cidrs.iter().any(|cidr| cidr.contains(peer.ip())) {
                    continue;
                }
                if limits
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .begin(peer.ip(), Instant::now())
                    .is_err()
                {
                    continue;
                }
                let tcp = Arc::new(tcp);
                let control = Arc::new(Control {
                    tcp: tcp.clone(),
                    ip: peer.ip(),
                    deadline: Instant::now() + proto::HANDSHAKE_TIMEOUT,
                    state: Mutex::new(ConnectionState::default()),
                    kill: AtomicBool::new(false),
                    ready: AtomicBool::new(false),
                    authenticated: AtomicBool::new(false),
                    done: AtomicBool::new(false),
                });
                let worker_control = control.clone();
                let worker_limits = limits.clone();
                let identity = identity.clone();
                let dir = dir.clone();
                let local_base = local_base.clone();
                let worker = thread::Builder::new()
                    .name("crewdesk-lan-connection".into())
                    .spawn(move || {
                        if serve(
                            tcp,
                            &identity,
                            &dir,
                            local_base,
                            &worker_control,
                            &worker_limits,
                        )
                        .is_err()
                        {
                            crate::log!(
                                "LAN connection closed after protocol or transport failure"
                            );
                        }
                        worker_control.shutdown();
                        let mut limits = worker_limits
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        if worker_control.authenticated.load(Ordering::Acquire) {
                            limits.end_authenticated();
                        } else {
                            limits.end_unauthenticated();
                        }
                        worker_control.done.store(true, Ordering::Release);
                    });
                match worker {
                    Ok(worker) => active.push(Active { control, worker }),
                    Err(_) => {
                        control.shutdown();
                        limits
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .end_unauthenticated();
                    }
                }
            }
        }
        thread::park_timeout(if listener.is_none() && active.is_empty() {
            RELOAD_INTERVAL
        } else {
            WATCH_INTERVAL
        });
    }
    drop(listener);
    while !active.is_empty() {
        for entry in &active {
            entry.control.shutdown();
        }
        let mut index = 0;
        while index < active.len() {
            if active[index].control.done.load(Ordering::Acquire) {
                let _ = active.swap_remove(index).worker.join();
            } else {
                index += 1;
            }
        }
        if !active.is_empty() {
            thread::park_timeout(WATCH_INTERVAL);
        }
    }
    if runtime_connected.is_some_and(|connected| connected != 0) {
        let _ = write_runtime(&dir, 0);
    }
}

fn respond(
    conn: &mut rustls::ServerConnection,
    tcp: &mut &TcpStream,
    identity: &tls::Identity,
    result: HelloResult,
) -> Result<()> {
    let hello = ServerHello {
        proto: proto::NET_PROTO,
        hub_id: identity.hub_id.clone(),
        hub_name: "CrewDesk Hub".into(),
        caps: proto::CAPS.iter().map(|cap| (*cap).into()).collect(),
        result,
    };
    proto::write_msg(&mut rustls::Stream::new(conn, tcp), &hello)?;
    Ok(())
}

fn connect_local(base: String) -> Result<Stream> {
    let (tx, rx) = mpsc::channel();
    // A busy Windows named pipe has no bounded connect API. Like ipc's probe, this
    // thread holds no server state and its result is dropped if the receiver times out.
    thread::Builder::new()
        .name("crewdesk-lan-ipc-probe".into())
        .spawn(move || {
            let _ = tx.send(crate::ipc::connect_named(&base));
        })?;
    rx.recv_timeout(IPC_TIMEOUT)
        .context("local IPC connect timed out")?
        .context("local IPC connect failed")
}

fn record_auth_rejection(limits: &Mutex<Limits>, ip: IpAddr, rejection: &devices::AuthRejection) {
    let mut limits = limits.lock().unwrap_or_else(|error| error.into_inner());
    if rejection.count_failure {
        limits.failure(ip, Instant::now());
    } else {
        limits.unknown_device_failure(ip, Instant::now());
    }
}

fn serve(
    tcp_owner: Arc<TcpStream>,
    identity: &tls::Identity,
    dir: &Path,
    local_base: String,
    control: &Arc<Control>,
    limits: &Arc<Mutex<Limits>>,
) -> Result<()> {
    let mut tcp = &*tcp_owner;
    // Winsock accept inherits the listener's nonblocking mode. Connection workers
    // use blocking TLS I/O; the watcher owns the absolute handshake deadline.
    tcp.set_nonblocking(false)?;
    tcp.set_read_timeout(Some(proto::HANDSHAKE_TIMEOUT))?;
    tcp.set_write_timeout(Some(proto::HANDSHAKE_TIMEOUT))?;
    let mut conn = rustls::ServerConnection::new(identity.config.clone())?;
    while conn.is_handshaking() {
        ensure!(
            !control.kill.load(Ordering::Acquire),
            "LAN connection cancelled"
        );
        conn.complete_io(&mut tcp)?;
    }
    ensure!(conn.alpn_protocol() == Some(tls::ALPN), "LAN ALPN mismatch");
    let hello: ClientHello = proto::read_limited(
        &mut rustls::Stream::new(&mut conn, &mut tcp),
        proto::MAX_HANDSHAKE_BYTES,
    )?;
    ensure!(
        Instant::now() < control.deadline && !control.kill.load(Ordering::Acquire),
        "LAN handshake timed out"
    );
    if hello.proto != proto::NET_PROTO {
        return respond(
            &mut conn,
            &mut tcp,
            identity,
            HelloResult::Rejected {
                code: RejectCode::BadVersion,
            },
        );
    }
    if hello.client_name.is_empty()
        || hello.client_name.chars().count() > 64
        || hello.client_name.chars().any(char::is_control)
    {
        return respond(
            &mut conn,
            &mut tcp,
            identity,
            HelloResult::Rejected {
                code: RejectCode::Unauthorized,
            },
        );
    }
    let exporter = conn.export_keying_material([0; 32], b"crewdesk-pair", None)?;
    match devices::verify_at(dir, &hello.auth, &exporter, now()) {
        Ok(Ok(())) => {}
        Ok(Err(rejection)) => {
            crate::log!("LAN authentication rejected");
            // A failed proof still spends its persisted attempt budget. This path
            // cannot issue credentials, even if another CLI replaces the pairing.
            if let Auth::Pair { device_name, proof } = &hello.auth
                && let Err(error) =
                    pairing::record_rejection_at(dir, now(), &exporter, device_name, proof)
            {
                crate::log!("LAN rejected-proof accounting unavailable: {error}");
            }
            record_auth_rejection(limits, control.ip, &rejection);
            return respond(
                &mut conn,
                &mut tcp,
                identity,
                HelloResult::Rejected {
                    code: rejection.code,
                },
            );
        }
        Err(_) => {
            return respond(
                &mut conn,
                &mut tcp,
                identity,
                HelloResult::Rejected {
                    code: RejectCode::Unauthorized,
                },
            );
        }
    }
    // Only verified credentials may reserve capacity or touch IPC. A valid proof
    // remains unconsumed until both succeed; the worker releases every reservation.
    let admitted = limits
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .authenticate();
    if let Err(code) = admitted {
        return respond(
            &mut conn,
            &mut tcp,
            identity,
            HelloResult::Rejected { code },
        );
    }
    control.authenticated.store(true, Ordering::Release);
    let local = match connect_local(local_base) {
        Ok(local) => Arc::new(local),
        Err(_) => {
            return respond(
                &mut conn,
                &mut tcp,
                identity,
                HelloResult::Rejected {
                    code: RejectCode::Busy,
                },
            );
        }
    };
    ensure!(
        Instant::now() < control.deadline && !control.kill.load(Ordering::Acquire),
        "LAN handshake cancelled before authentication"
    );
    // Recheck under the storage lock before committing: another connection may
    // have consumed the code, or a local revoke may have removed the token.
    let authenticated =
        match devices::authenticate_for_server_at(dir, &hello.auth, &exporter, control.ip, now()) {
            Ok(Ok(authenticated)) => authenticated,
            Ok(Err(rejection)) => {
                record_auth_rejection(limits, control.ip, &rejection);
                crate::log!("LAN authentication rejected");
                return respond(
                    &mut conn,
                    &mut tcp,
                    identity,
                    HelloResult::Rejected {
                        code: rejection.code,
                    },
                );
            }
            Err(_) => {
                return respond(
                    &mut conn,
                    &mut tcp,
                    identity,
                    HelloResult::Rejected {
                        code: RejectCode::Unauthorized,
                    },
                );
            }
        };
    {
        let mut state = control
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.local = Some(local.clone());
        state.device_id = Some(authenticated.device_id);
    }
    ensure!(
        !control.kill.load(Ordering::Acquire),
        "LAN connection cancelled"
    );
    respond(
        &mut conn,
        &mut tcp,
        identity,
        HelloResult::Accepted {
            issued: authenticated.issued,
        },
    )?;
    tcp.set_read_timeout(None)?;
    tcp.set_write_timeout(None)?;
    let (reader, writer) = duplex::split(rustls::Connection::Server(conn), tcp.try_clone()?);
    control
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .writer = Some(writer.clone());
    control.ready.store(true, Ordering::Release);
    let upstream_control = control.clone();
    let upstream_local = local.clone();
    let upstream = thread::Builder::new()
        .name("crewdesk-lan-upstream".into())
        .spawn(move || {
            let _ = ingress::pump(reader, &*upstream_local, &upstream_control.kill);
            upstream_control.shutdown();
        })?;
    let _ = pump(&*local, writer, &control.kill);
    control.shutdown();
    let _ = upstream.join();
    Ok(())
}

fn pump(mut source: impl Read, mut destination: impl Write, kill: &AtomicBool) -> io::Result<()> {
    let mut bytes = [0; 8192];
    while !kill.load(Ordering::Acquire) {
        let count = source.read(&mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        if kill.load(Ordering::Acquire) {
            return Ok(());
        }
        destination.write_all(&bytes[..count])?;
    }
    Ok(())
}

#[cfg(test)]
mod pairing_reload_tests {
    use super::*;
    use crate::net::devices::TestDir;

    #[test]
    fn malformed_pairing_file_does_not_fail_the_reload() {
        let dir = TestDir::new();
        let path = dir.0.join("pairing.json");
        std::fs::write(&path, b"not-json").unwrap();
        let mut last = None;
        expire_pairing(&dir.0, 1_000, &mut last);
        let first = last.clone();
        assert!(first.is_some());
        expire_pairing(&dir.0, 1_001, &mut last);
        assert_eq!(last, first);
        assert_eq!(std::fs::read(&path).unwrap(), b"not-json");
    }
}
