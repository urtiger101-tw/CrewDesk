//! Real loopback TLS and private local-socket integration; never uses an inherited daemon.
mod common;

use crew::net::duplex::{self, TlsReader, TlsWriter};
use crew::net::proto::{self, Auth, ClientHello, HelloResult, Issued, RejectCode, ServerHello};
use crew::net::{devices, pairing, server, tls};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, Stream, prelude::*,
};
use rustls::pki_types::{CertificateDer, pem::PemObject};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct PrivateRoot(PathBuf);

impl PrivateRoot {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("crewdesk-lan-test-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn socket(&self) -> String {
        format!("{}.sock", self.0.file_name().unwrap().to_str().unwrap())
    }
}

impl Drop for PrivateRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn local_name(base: &str) -> Name<'static> {
    if GenericNamespaced::is_supported() {
        base.to_owned().to_ns_name::<GenericNamespaced>().unwrap()
    } else {
        std::env::temp_dir()
            .join(base)
            .to_fs_name::<GenericFilePath>()
            .unwrap()
    }
}

struct Echo {
    socket: String,
    stop: Arc<AtomicBool>,
    connections: Arc<AtomicUsize>,
    worker: Option<JoinHandle<()>>,
}

impl Echo {
    fn new(socket: String) -> Self {
        let listener = ListenerOptions::new()
            .name(local_name(&socket))
            .create_sync()
            .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let connections = Arc::new(AtomicUsize::new(0));
        let accepted = connections.clone();
        let worker = thread::spawn(move || {
            let mut workers = Vec::new();
            while let Ok(stream) = listener.accept() {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                accepted.fetch_add(1, Ordering::AcqRel);
                workers.push(thread::spawn(move || {
                    let _ = std::io::copy(&mut &stream, &mut &stream);
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });
        Self {
            socket,
            stop,
            connections,
            worker: Some(worker),
        }
    }
}

impl Drop for Echo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = Stream::connect(local_name(&self.socket));
        let _ = self.worker.take().unwrap().join();
    }
}

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "condition did not become true within four seconds"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

/// Reads until the server closes the stream (`Ok(0)` or a reset) or `within` elapses. A
/// still-open socket returns its final timeout error, so callers assert on the outcome.
fn read_until_closed(stream: &mut TcpStream, within: Duration) -> std::io::Result<usize> {
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let deadline = Instant::now() + within;
    loop {
        match stream.read(&mut [0]) {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) && Instant::now() < deadline => {}
            outcome => return outcome,
        }
    }
}

struct Hub {
    handle: Option<server::ServerHandle>,
    echo: Option<Echo>,
    _root: PrivateRoot,
    dir: PathBuf,
    address: SocketAddr,
}

impl Hub {
    fn new() -> Self {
        Self::with_config(|_| {})
    }

    fn with_config(change: impl FnOnce(&mut server::LanConfig)) -> Self {
        let root = PrivateRoot::new();
        let dir = root.0.join("lan");
        let address = free_address();
        let mut config = server::LanConfig {
            enabled: true,
            listen: address,
            ..Default::default()
        };
        change(&mut config);
        server::save_config(&dir, &config).unwrap();
        let echo = Echo::new(root.socket());
        let handle = server::start_at(dir.clone(), root.socket()).unwrap();
        let hub = Self {
            handle: Some(handle),
            echo: Some(echo),
            _root: root,
            dir,
            address,
        };
        until(|| hub.dir.join("cert.pem").is_file());
        until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok());
        hub
    }

    fn pair(&self) -> (Peer, Issued, String, String) {
        let code = pairing::create_at(&self.dir, server::now()).unwrap().code;
        let mut peer = Peer::connect(&self.dir, self.address, tls::ALPN);
        let proof = pairing::proof(
            &code,
            &peer.reader.exporter(b"crewdesk-pair").unwrap(),
            "integration",
        );
        let result = peer.hello(Auth::Pair {
            device_name: "integration".into(),
            proof: proof.clone(),
        });
        let HelloResult::Accepted {
            issued: Some(issued),
        } = result.result
        else {
            panic!("pairing was not accepted");
        };
        (peer, issued, code, proof)
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        drop(self.handle.take());
        drop(self.echo.take());
    }
}

struct Peer {
    reader: TlsReader,
    writer: TlsWriter,
}

impl Peer {
    fn connect(dir: &Path, address: SocketAddr, alpn: &[u8]) -> Self {
        let cert =
            CertificateDer::from_pem_slice(&std::fs::read(dir.join("cert.pem")).unwrap()).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert).unwrap();
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        config.alpn_protocols = vec![alpn.to_vec()];
        let mut conn = rustls::Connection::Client(
            rustls::ClientConnection::new(Arc::new(config), "localhost".try_into().unwrap())
                .unwrap(),
        );
        let mut tcp = TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(7))).unwrap();
        tcp.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        while conn.is_handshaking() {
            conn.complete_io(&mut tcp).unwrap();
        }
        let (reader, writer) = duplex::split(conn, tcp);
        Self { reader, writer }
    }

    fn hello(&mut self, auth: Auth) -> ServerHello {
        proto::write_msg(
            &mut self.writer,
            &ClientHello {
                proto: proto::NET_PROTO,
                client_name: "integration".into(),
                auth,
            },
        )
        .unwrap();
        proto::read_limited(&mut self.reader, proto::MAX_HANDSHAKE_BYTES).unwrap()
    }

    fn closed(&mut self) {
        let started = Instant::now();
        let result = self.reader.read(&mut [0]);
        assert!(
            matches!(result, Ok(0) | Err(_)),
            "closed connection returned application data"
        );
        if let Err(error) = result {
            assert!(
                !matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ),
                "connection did not close before the socket timeout"
            );
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "connection did not close within three seconds"
        );
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.writer.shutdown();
    }
}

#[test]
fn paired_tls_bridge_round_trips_bytes_and_revoke_closes_existing_connection() {
    let hub = Hub::new();
    let (mut peer, issued, _, _) = hub.pair();
    let payload: Vec<_> = (0..65536).map(|n| (n % 251) as u8).collect();
    peer.writer.write_all(&payload).unwrap();
    let mut received = vec![0; payload.len()];
    peer.reader.read_exact(&mut received).unwrap();
    assert_eq!(received, payload);
    let saved = std::fs::read_to_string(hub.dir.join("devices.json")).unwrap();
    assert!(
        !saved.contains(&issued.token),
        "device store contained an issued token"
    );
    until(|| {
        std::fs::read(hub.dir.join("runtime.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|runtime| runtime["connected"] == 1)
    });
    assert_eq!(devices::revoke_at(&hub.dir, &issued.device_id).unwrap(), 1);
    peer.closed();
    let mut again = Peer::connect(&hub.dir, hub.address, tls::ALPN);
    assert_eq!(
        again
            .hello(Auth::Token {
                device_id: issued.device_id,
                token: issued.token
            })
            .result,
        HelloResult::Rejected {
            code: RejectCode::Unauthorized
        }
    );
}

#[test]
fn token_authentication_disable_and_drop_close_both_bridge_directions() {
    let mut hub = Hub::new();
    let (peer, issued, _, _) = hub.pair();
    drop(peer);
    let mut authenticated = Peer::connect(&hub.dir, hub.address, tls::ALPN);
    assert!(matches!(
        authenticated
            .hello(Auth::Token {
                device_id: issued.device_id,
                token: issued.token
            })
            .result,
        HelloResult::Accepted { issued: None }
    ));
    let mut config = server::load_config(&hub.dir).unwrap();
    config.enabled = false;
    server::save_config(&hub.dir, &config).unwrap();
    authenticated.closed();
    until(|| TcpStream::connect_timeout(&hub.address, Duration::from_millis(100)).is_err());
    config.enabled = true;
    server::save_config(&hub.dir, &config).unwrap();
    until(|| TcpStream::connect_timeout(&hub.address, Duration::from_millis(100)).is_ok());
    let (mut reenabled, _, _, _) = hub.pair();
    let started = Instant::now();
    drop(hub.handle.take());
    assert!(started.elapsed() < Duration::from_secs(3));
    reenabled.closed();
    assert!(TcpStream::connect_timeout(&hub.address, Duration::from_millis(100)).is_err());
}

#[test]
fn drop_cancels_raw_and_tls_preauthentication_reads() {
    for tls_handshake in [false, true] {
        let mut hub = Hub::new();
        let mut raw = None;
        let mut peer = None;
        if tls_handshake {
            peer = Some(Peer::connect(&hub.dir, hub.address, tls::ALPN));
        } else {
            raw = Some(TcpStream::connect(hub.address).unwrap());
        }
        thread::sleep(Duration::from_millis(150));
        let started = Instant::now();
        drop(hub.handle.take());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "preauthentication shutdown exceeded three seconds"
        );
        if let Some(peer) = &mut peer {
            peer.closed();
        }
        if let Some(raw) = &mut raw {
            raw.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let result = raw.read(&mut [0]);
            assert!(
                !matches!(&result, Err(error) if matches!(error.kind(),std::io::ErrorKind::TimedOut|std::io::ErrorKind::WouldBlock))
            );
            assert!(matches!(result, Ok(0) | Err(_)));
        }
    }
}

#[test]
fn forbidden_cidr_and_seventeenth_unauthenticated_connection_are_closed() {
    // Generous bound: the server closes these as soon as it accepts them, but a loaded
    // runner may take seconds to schedule the accept loop.
    const CLOSE_WITHIN: Duration = Duration::from_secs(10);
    let hub = Hub::with_config(|config| config.allow_cidrs = vec!["10.0.0.0/8".into()]);
    let mut forbidden = TcpStream::connect(hub.address).unwrap();
    let result = read_until_closed(&mut forbidden, CLOSE_WITHIN);
    assert!(
        !matches!(&result, Err(error) if matches!(error.kind(),std::io::ErrorKind::TimedOut|std::io::ErrorKind::WouldBlock)),
        "forbidden source was left open"
    );
    assert!(matches!(result, Ok(0) | Err(_)));
    let hub = Hub::new();
    // The accept loop is single-threaded and counts each connection on accept. Connections
    // complete in connect order, so the excess connection below is counted after all 16.
    let pending: Vec<_> = (0..16)
        .map(|_| TcpStream::connect(hub.address).unwrap())
        .collect();
    let mut excess = TcpStream::connect(hub.address).unwrap();
    let result = read_until_closed(&mut excess, CLOSE_WITHIN);
    assert!(
        !matches!(&result, Err(error) if matches!(error.kind(),std::io::ErrorKind::TimedOut|std::io::ErrorKind::WouldBlock)),
        "seventeenth connection was left open"
    );
    assert!(matches!(result, Ok(0) | Err(_)));
    drop(pending);
}

#[test]
fn absolute_deadline_closes_quiet_and_slow_trickle_clients() {
    let hub = Hub::new();
    let mut quiet = TcpStream::connect(hub.address).unwrap();
    quiet
        .set_read_timeout(Some(Duration::from_secs(7)))
        .unwrap();
    let started = Instant::now();
    let result = quiet.read(&mut [0]);
    assert!(matches!(result, Ok(0) | Err(_)));
    assert!(
        started.elapsed() < Duration::from_millis(5800),
        "quiet client exceeded the absolute deadline"
    );
    let mut slow = Peer::connect(&hub.dir, hub.address, tls::ALPN);
    slow.writer.write_all(&400u32.to_le_bytes()).unwrap();
    let mut writer = slow.writer.clone();
    let trickle = thread::spawn(move || {
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(400));
            if writer.write_all(b" ").is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let result = slow.reader.read(&mut [0]);
    assert!(matches!(result, Ok(0) | Err(_)));
    assert!(
        started.elapsed() < Duration::from_millis(5800),
        "slow trickle extended the absolute deadline"
    );
    slow.writer.shutdown();
    trickle.join().unwrap();
}

#[test]
fn oversized_hello_bad_version_and_invalid_client_name_are_rejected() {
    let hub = Hub::new();
    let mut huge = Peer::connect(&hub.dir, hub.address, tls::ALPN);
    huge.writer.write_all(&4097u32.to_le_bytes()).unwrap();
    huge.closed();
    for (version, name, code) in [
        (999, "client", RejectCode::BadVersion),
        (proto::NET_PROTO, "bad\nname", RejectCode::Unauthorized),
    ] {
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        proto::write_msg(
            &mut peer.writer,
            &ClientHello {
                proto: version,
                client_name: name.into(),
                auth: Auth::Token {
                    device_id: "0000000000000000".into(),
                    token: "synthetic".into(),
                },
            },
        )
        .unwrap();
        let reply: ServerHello =
            proto::read_limited(&mut peer.reader, proto::MAX_HANDSHAKE_BYTES).unwrap();
        assert_eq!(reply.result, HelloResult::Rejected { code });
    }
}

#[test]
fn client_name_limit_counts_unicode_characters() {
    let hub = Hub::new();
    for count in [64, 65] {
        let code = pairing::create_at(&hub.dir, server::now()).unwrap().code;
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        let proof = pairing::proof(
            &code,
            &peer.reader.exporter(b"crewdesk-pair").unwrap(),
            "unicode",
        );
        proto::write_msg(
            &mut peer.writer,
            &ClientHello {
                proto: proto::NET_PROTO,
                client_name: "界".repeat(count),
                auth: Auth::Pair {
                    device_name: "unicode".into(),
                    proof,
                },
            },
        )
        .unwrap();
        let reply: ServerHello =
            proto::read_limited(&mut peer.reader, proto::MAX_HANDSHAKE_BYTES).unwrap();
        if count == 64 {
            assert!(matches!(reply.result, HelloResult::Accepted { .. }));
        } else {
            assert_eq!(
                reply.result,
                HelloResult::Rejected {
                    code: RejectCode::Unauthorized
                }
            );
        }
    }
}

#[test]
fn five_authentication_failures_block_the_source_ip() {
    let hub = Hub::new();
    let (peer, issued, _, _) = hub.pair();
    drop(peer);
    for _ in 0..5 {
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        assert_eq!(
            peer.hello(Auth::Token {
                device_id: issued.device_id.clone(),
                token: "synthetic-invalid".into()
            })
            .result,
            HelloResult::Rejected {
                code: RejectCode::Unauthorized
            }
        );
    }
    let mut blocked = TcpStream::connect(hub.address).unwrap();
    blocked
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let result = blocked.read(&mut [0]);
    assert!(
        !matches!(&result,Err(error) if matches!(error.kind(),std::io::ErrorKind::TimedOut|std::io::ErrorKind::WouldBlock))
    );
    assert!(matches!(result, Ok(0) | Err(_)));
}

#[test]
fn reverify_invalid_credentials_never_reach_local_ipc() {
    let hub = Hub::new();
    for auth in [
        Auth::Token {
            device_id: "0000000000000000".into(),
            token: "invalid".into(),
        },
        Auth::Pair {
            device_name: "invalid".into(),
            proof: "00".repeat(32),
        },
    ] {
        let expected = match &auth {
            Auth::Token { .. } => RejectCode::Unauthorized,
            Auth::Pair { .. } => RejectCode::PairingFailed,
        };
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        assert_eq!(
            peer.hello(auth).result,
            HelloResult::Rejected { code: expected }
        );
    }
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        hub.echo
            .as_ref()
            .unwrap()
            .connections
            .load(Ordering::Acquire),
        0,
        "unverified credentials reached local IPC"
    );
}

#[test]
fn reverify_invalid_credentials_never_receive_busy_at_capacity() {
    let hub = Hub::with_config(|config| config.max_conns = 1);
    let (_active, _, _, _) = hub.pair();
    for auth in [
        Auth::Token {
            device_id: "0000000000000000".into(),
            token: "invalid".into(),
        },
        Auth::Pair {
            device_name: "invalid".into(),
            proof: "00".repeat(32),
        },
    ] {
        let expected = match &auth {
            Auth::Token { .. } => RejectCode::Unauthorized,
            Auth::Pair { .. } => RejectCode::PairingFailed,
        };
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        assert_eq!(
            peer.hello(auth).result,
            HelloResult::Rejected { code: expected }
        );
    }
    assert_eq!(
        hub.echo
            .as_ref()
            .unwrap()
            .connections
            .load(Ordering::Acquire),
        1
    );
}

#[test]
fn reverify_unknown_ids_are_throttled_after_thirty_retries() {
    let hub = Hub::new();
    for _ in 0..30 {
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        assert_eq!(
            peer.hello(Auth::Token {
                device_id: "0000000000000000".into(),
                token: "invalid".into()
            })
            .result,
            HelloResult::Rejected {
                code: RejectCode::Unauthorized
            }
        );
    }
    let mut tcp = TcpStream::connect(hub.address).unwrap();
    tcp.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let result = tcp.read(&mut [0]);
    assert!(
        !matches!(result, Err(ref error) if matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)),
        "unknown-id retries were not throttled"
    );
}

#[test]
fn reverify_failed_proofs_spend_attempts_without_touching_local_ipc() {
    let hub = Hub::new();
    let code = pairing::create_at(&hub.dir, server::now()).unwrap();
    for attempts_left in (2..=4).rev() {
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        assert_eq!(
            peer.hello(Auth::Pair {
                device_name: "laptop".into(),
                proof: "00".repeat(32)
            })
            .result,
            HelloResult::Rejected {
                code: RejectCode::PairingFailed
            }
        );
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(hub.dir.join("pairing.json")).unwrap()).unwrap();
        assert_eq!(record["attempts_left"], attempts_left);
        assert_eq!(
            hub.echo
                .as_ref()
                .unwrap()
                .connections
                .load(Ordering::Acquire),
            0
        );
    }
    let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
    let proof = pairing::proof(
        &code.code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "laptop",
    );
    assert!(matches!(
        peer.hello(Auth::Pair {
            device_name: "laptop".into(),
            proof
        })
        .result,
        HelloResult::Accepted { issued: Some(_) }
    ));
}

#[cfg(windows)]
#[test]
fn reverify_empty_unsafe_lan_directory_has_actionable_enable_error() {
    let cli = Cli {
        root: PrivateRoot::new(),
        started: false,
    };
    let dir = cli.root.0.join("lan");
    std::fs::create_dir(&dir).unwrap();
    let output = cli.run(&["lan", "enable", "--listen", &free_address().to_string()]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(&dir.display().to_string()),
        "enable context lost the unsafe path: {error}"
    );
    assert!(error.contains("powershell.exe") && error.contains("re-pair"));
    assert!(!dir.join("lan.toml").exists());
    assert!(!dir.join("key.pem").exists());
}

#[test]
fn security_busy_capacity_preserves_pairing_and_device_registry() {
    let hub = Hub::with_config(|config| config.max_conns = 1);
    let (_active, _, _, _) = hub.pair();
    let before = std::fs::read(hub.dir.join("devices.json")).unwrap();
    let code = pairing::create_at(&hub.dir, server::now()).unwrap();
    let pairing_before = std::fs::read(hub.dir.join("pairing.json")).unwrap();
    let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
    let proof = pairing::proof(
        &code.code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "retry",
    );
    assert_eq!(
        peer.hello(Auth::Pair {
            device_name: "retry".into(),
            proof
        })
        .result,
        HelloResult::Rejected {
            code: RejectCode::Busy
        }
    );
    assert_eq!(
        std::fs::read(hub.dir.join("pairing.json")).unwrap(),
        pairing_before
    );
    assert_eq!(std::fs::read(hub.dir.join("devices.json")).unwrap(), before);
}

#[test]
fn security_missing_local_ipc_preserves_pairing_and_device_registry() {
    let root = PrivateRoot::new();
    let dir = root.0.join("lan");
    let address = free_address();
    server::save_config(
        &dir,
        &server::LanConfig {
            enabled: true,
            listen: address,
            ..Default::default()
        },
    )
    .unwrap();
    let _handle = server::start_at(dir.clone(), root.socket()).unwrap();
    until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok());
    let code = pairing::create_at(&dir, server::now()).unwrap();
    let before = std::fs::read(dir.join("pairing.json")).unwrap();
    let mut peer = Peer::connect(&dir, address, tls::ALPN);
    let proof = pairing::proof(
        &code.code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "retry",
    );
    assert_eq!(
        peer.hello(Auth::Pair {
            device_name: "retry".into(),
            proof
        })
        .result,
        HelloResult::Rejected {
            code: RejectCode::Busy
        }
    );
    assert_eq!(std::fs::read(dir.join("pairing.json")).unwrap(), before);
    assert!(!dir.join("devices.json").exists());
}

#[test]
fn security_revoked_retries_do_not_block_another_device_on_the_same_ip() {
    let hub = Hub::new();
    let (peer, revoked, _, _) = hub.pair();
    drop(peer);
    devices::revoke_at(&hub.dir, &revoked.device_id).unwrap();
    for _ in 0..8 {
        let mut peer = Peer::connect(&hub.dir, hub.address, tls::ALPN);
        assert_eq!(
            peer.hello(Auth::Token {
                device_id: revoked.device_id.clone(),
                token: revoked.token.clone()
            })
            .result,
            HelloResult::Rejected {
                code: RejectCode::Unauthorized
            }
        );
    }
    let (_peer, _issued, _, _) = hub.pair();
}

#[test]
fn security_locked_registry_closes_active_connections_instead_of_stalling_revocation() {
    let hub = Hub::new();
    let (mut peer, _, _, _) = hub.pair();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(hub.dir.join(".lock"))
        .unwrap();
    lock.lock().unwrap();
    peer.closed();
    until(|| TcpStream::connect_timeout(&hub.address, Duration::from_millis(100)).is_err());
    drop(lock);
}

#[cfg(windows)]
#[test]
fn security_unsafe_existing_acl_refuses_enable_and_stops_listener() {
    let hub = Hub::new();
    let (mut peer, _, _, _) = hub.pair();
    let output = std::process::Command::new(PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32/WindowsPowerShell/v1.0/powershell.exe"))
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; $p=$env:LAN_ACL_TEST_PATH; $a=[System.IO.Directory]::GetAccessControl($p); $r=[System.Security.AccessControl.FileSystemAccessRule]::new([System.Security.Principal.SecurityIdentifier]::new('S-1-1-0'), 'ReadAndExecute', 'ContainerInherit,ObjectInherit', 'None', 'Allow'); $a.AddAccessRule($r); [System.IO.Directory]::SetAccessControl($p,$a)"
        ]).env("LAN_ACL_TEST_PATH", &hub.dir).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = common::command(&hub._root.0)
        .env("CREWDESK_SOCKET", hub._root.socket())
        .args(["lan", "enable", "--listen", &hub.address.to_string()])
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "lan enable accepted an unsafe existing ACL"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("ACL"));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(&hub.dir.display().to_string()),
        "ACL error omits its exact path"
    );
    assert!(
        error.contains("powershell.exe"),
        "ACL error omits an executable repair command"
    );
    assert!(error.contains("re-pair") && error.contains("exposed") && error.contains("rotate"));
    peer.closed();
    until(|| TcpStream::connect_timeout(&hub.address, Duration::from_millis(100)).is_err());
}

#[test]
fn security_status_of_a_never_enabled_hub_creates_no_lan_state() {
    let cli = Cli {
        root: PrivateRoot::new(),
        started: false,
    };
    let value: serde_json::Value =
        serde_json::from_str(&cli.ok(&["lan", "status", "--json"])).unwrap();
    assert_eq!(value["enabled"], false);
    assert!(!cli.root.0.join("lan").exists());
}

#[test]
fn malformed_configuration_or_device_registry_fail_closed() {
    for name in ["lan.toml", "devices.json"] {
        let hub = Hub::new();
        let (mut peer, _, _, _) = hub.pair();
        devices::with_lan_lock(&hub.dir, |locked| locked.write_atomic(name, b"malformed")).unwrap();
        peer.closed();
        until(|| TcpStream::connect_timeout(&hub.address, Duration::from_millis(100)).is_err());
    }
}

#[test]
fn security_disabled_watcher_creates_no_state_even_on_drop() {
    let root = PrivateRoot::new();
    let dir = root.0.join("lan");
    let handle = server::start_at(dir.clone(), root.socket()).unwrap();
    thread::sleep(Duration::from_millis(1250));
    assert!(!dir.exists(), "disabled watcher created LAN state");
    drop(handle);
    assert!(!dir.exists(), "disabled watcher shutdown created LAN state");
}

#[test]
fn security_unchanged_enabled_runtime_is_not_rewritten() {
    let hub = Hub::new();
    let path = hub.dir.join("runtime.json");
    until(|| path.exists());
    let bytes = std::fs::read(&path).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    thread::sleep(Duration::from_millis(2200));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );
}

#[test]
fn absent_configuration_stays_disabled_and_explicit_disabled_port_is_not_bound() {
    let root = PrivateRoot::new();
    let dir = root.0.join("lan");
    assert!(!server::load_config(&dir).unwrap().enabled);
    assert!(!dir.exists(), "reading absent configuration created files");
    let handle = server::start_at(dir.clone(), root.socket()).unwrap();
    thread::sleep(Duration::from_millis(1200));
    assert!(!dir.exists(), "disabled watcher created LAN state");
    assert!(
        !dir.join("cert.pem").exists(),
        "disabled hub created a TLS identity"
    );
    let config = server::LanConfig {
        listen: free_address(),
        ..Default::default()
    };
    server::save_config(&dir, &config).unwrap();
    thread::sleep(Duration::from_millis(1200));
    assert!(TcpStream::connect_timeout(&config.listen, Duration::from_millis(100)).is_err());
    drop(handle);
}

#[test]
fn security_hub_refuses_tls12_only_clients() {
    let hub = Hub::new();
    let cert =
        CertificateDer::from_pem_slice(&std::fs::read(hub.dir.join("cert.pem")).unwrap()).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert).unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS12])
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![tls::ALPN.to_vec()];
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), "localhost".try_into().unwrap()).unwrap();
    let mut tcp = TcpStream::connect(hub.address).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    assert!(conn.complete_io(&mut tcp).is_err(), "hub accepted TLS1.2");
}

#[cfg(windows)]
#[test]
fn security_firewall_hint_is_a_normal_windows_path() {
    let mut cli = Cli {
        root: PrivateRoot::new(),
        started: false,
    };
    let text = cli.ok(&["lan", "enable", "--listen", &free_address().to_string()]);
    cli.started = true;
    assert!(text.contains("netsh advfirewall"));
    assert!(
        !text.contains(r"\\?\"),
        "firewall hint contains a verbatim path"
    );
}

#[test]
fn mismatched_alpn_is_rejected_by_real_tls_negotiation() {
    let hub = Hub::new();
    let cert =
        CertificateDer::from_pem_slice(&std::fs::read(hub.dir.join("cert.pem")).unwrap()).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert).unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), "localhost".try_into().unwrap()).unwrap();
    let mut tcp = TcpStream::connect(hub.address).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    assert!(conn.complete_io(&mut tcp).is_err());
}

struct Cli {
    root: PrivateRoot,
    started: bool,
}

impl Cli {
    fn run(&self, args: &[&str]) -> Output {
        common::command(&self.root.0)
            .env("CREWDESK_SOCKET", self.root.socket())
            .env("CREWDESK_LOG", self.root.0.join("server.log"))
            .env("CREWDESK_LANG", "en")
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "CLI failed for {}: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        if self.started {
            let _ = self.run(&["server", "stop"]);
        }
    }
}

#[test]
fn isolated_cli_lifecycle_never_logs_issued_credentials() {
    let mut cli = Cli {
        root: PrivateRoot::new(),
        started: false,
    };
    for args in [
        &["lan", "enable", "--listen", "127.0.0.1:0"][..],
        &["lan", "enable", "--listen", "0.0.0.0:7420"][..],
        &["lan", "unknown"][..],
    ] {
        assert!(!cli.run(args).status.success());
        assert!(
            !cli.root.0.join("lan").exists(),
            "invalid CLI arguments created LAN files"
        );
    }
    let initial: serde_json::Value =
        serde_json::from_str(&cli.ok(&["lan", "status", "--json"])).unwrap();
    assert_eq!(initial["enabled"], false);
    let address = free_address();
    cli.started = true;
    cli.ok(&["lan", "enable", "--listen", &address.to_string()]);
    until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok());
    let pairing = cli.ok(&["lan", "pair"]);
    let code = pairing
        .lines()
        .find_map(|line| line.strip_prefix("Pairing code: "))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    assert_eq!(code.len(), 6);
    let dir = cli.root.0.join("lan");
    let mut peer = Peer::connect(&dir, address, tls::ALPN);
    let proof = pairing::proof(
        code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "cli-test",
    );
    let reply = peer.hello(Auth::Pair {
        device_name: "cli-test".into(),
        proof: proof.clone(),
    });
    let HelloResult::Accepted {
        issued: Some(issued),
    } = reply.result
    else {
        panic!("CLI pair was not accepted")
    };
    let listed = cli.ok(&["lan", "devices", "--json"]);
    assert!(listed.contains(&issued.device_id));
    assert!(!listed.contains(&issued.token));
    assert!(!listed.contains("token_sha256"));
    let mut invalid = Peer::connect(&dir, address, tls::ALPN);
    assert!(matches!(
        invalid
            .hello(Auth::Token {
                device_id: issued.device_id.clone(),
                token: "sentinel-invalid-token".into()
            })
            .result,
        HelloResult::Rejected {
            code: RejectCode::Unauthorized
        }
    ));
    cli.ok(&["lan", "revoke", &issued.device_id]);
    peer.closed();
    cli.ok(&["lan", "disable"]);
    until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_err());
    let log = std::fs::read_to_string(cli.root.0.join("server.log")).unwrap();
    assert!(
        log.contains("LAN authentication rejected"),
        "log assertion did not observe an authentication event"
    );
    for secret in [&issued.token, code, &proof, "sentinel-invalid-token"] {
        assert!(
            !log.contains(secret),
            "server log contained credential material"
        );
    }
}

struct IngressRecorder {
    socket: String,
    stop: Arc<AtomicBool>,
    accepted: Arc<Mutex<Vec<Stream>>>,
    worker: Option<JoinHandle<()>>,
}

impl IngressRecorder {
    fn new(socket: String) -> Self {
        let listener = ListenerOptions::new()
            .name(local_name(&socket))
            .create_sync()
            .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let accepted = Arc::new(Mutex::new(Vec::new()));
        let accepted_clone = accepted.clone();
        let worker = thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                accepted_clone.lock().unwrap().push(stream);
            }
        });
        Self {
            socket,
            stop,
            accepted,
            worker: Some(worker),
        }
    }
}

impl Drop for IngressRecorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = Stream::connect(local_name(&self.socket));
        let _ = self.worker.take().unwrap().join();
    }
}

#[test]
fn lan_bridge_ingress_strips_image_previews_and_preserves_trailing_and_downstream() {
    let root = PrivateRoot::new();
    let dir = root.0.join("lan");
    let address = free_address();
    let config = server::LanConfig {
        enabled: true,
        listen: address,
        ..Default::default()
    };
    server::save_config(&dir, &config).unwrap();
    let recorder = IngressRecorder::new(root.socket());
    let _handle = server::start_at(dir.clone(), root.socket()).unwrap();
    until(|| dir.join("cert.pem").is_file());
    until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok());

    let code = pairing::create_at(&dir, server::now()).unwrap().code;
    let mut peer = Peer::connect(&dir, address, tls::ALPN);
    let proof = pairing::proof(
        &code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "ingress-client",
    );
    let result = peer.hello(Auth::Pair {
        device_name: "ingress-client".into(),
        proof,
    });
    assert!(matches!(result.result, HelloResult::Accepted { .. }));

    until(|| !recorder.accepted.lock().unwrap().is_empty());
    let mut local = recorder.accepted.lock().unwrap().remove(0);

    // 1. Paired remote sends AttachGrid with optional image_previews + trailing bytes.
    let hello = crew::desktop_protocol::GridHello {
        optional_capabilities: vec![
            "terminal".into(),
            "image_previews".into(),
            "custom_cap".into(),
        ],
        ..Default::default()
    };
    let hello_json = serde_json::to_vec(&serde_json::json!({
        "Hello": {
            "AttachGrid": hello
        }
    }))
    .unwrap();
    let trailing = b"__TRAILING_STREAM_VERBATIM__";
    let mut wire = Vec::new();
    wire.extend_from_slice(&(hello_json.len() as u32).to_le_bytes());
    wire.extend_from_slice(&hello_json);
    wire.extend_from_slice(trailing);

    peer.writer.write_all(&wire).unwrap();

    // 2. Fake local IPC receives valid frame without image_previews followed by trailing bytes verbatim.
    let mut len_bytes = [0u8; 4];
    local.read_exact(&mut len_bytes).unwrap();
    let frame_len = u32::from_le_bytes(len_bytes) as usize;
    let mut body = vec![0u8; frame_len];
    local.read_exact(&mut body).unwrap();

    let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let optional: Vec<String> =
        serde_json::from_value(val["Hello"]["AttachGrid"]["optional_capabilities"].clone())
            .unwrap();
    assert_eq!(optional, vec!["terminal", "custom_cap"]);
    assert!(!optional.contains(&"image_previews".to_string()));

    let mut trailing_recv = vec![0u8; trailing.len()];
    local.read_exact(&mut trailing_recv).unwrap();
    assert_eq!(&trailing_recv, trailing);

    // 3. Downstream bytes reach the client.
    let downstream_msg = b"DOWNSTREAM_REPLY_TO_CLIENT";
    local.write_all(downstream_msg).unwrap();
    local.flush().unwrap();

    let mut peer_recv = vec![0u8; downstream_msg.len()];
    peer.reader.read_exact(&mut peer_recv).unwrap();
    assert_eq!(&peer_recv, downstream_msg);
}

#[test]
fn lan_bridge_ingress_passes_non_grid_command_byte_identical() {
    let root = PrivateRoot::new();
    let dir = root.0.join("lan");
    let address = free_address();
    let config = server::LanConfig {
        enabled: true,
        listen: address,
        ..Default::default()
    };
    server::save_config(&dir, &config).unwrap();
    let recorder = IngressRecorder::new(root.socket());
    let _handle = server::start_at(dir.clone(), root.socket()).unwrap();
    until(|| dir.join("cert.pem").is_file());
    until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok());

    let code = pairing::create_at(&dir, server::now()).unwrap().code;
    let mut peer = Peer::connect(&dir, address, tls::ALPN);
    let proof = pairing::proof(
        &code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "ingress-non-grid",
    );
    let result = peer.hello(Auth::Pair {
        device_name: "ingress-non-grid".into(),
        proof,
    });
    assert!(matches!(result.result, HelloResult::Accepted { .. }));

    until(|| !recorder.accepted.lock().unwrap().is_empty());
    let mut local = recorder.accepted.lock().unwrap().remove(0);

    let list_json = serde_json::to_vec(&serde_json::json!({
        "Hello": "List"
    }))
    .unwrap();
    let trailing = b"tail_bytes_verbatim";
    let mut wire = Vec::new();
    wire.extend_from_slice(&(list_json.len() as u32).to_le_bytes());
    wire.extend_from_slice(&list_json);
    wire.extend_from_slice(trailing);

    peer.writer.write_all(&wire).unwrap();

    let mut received = vec![0u8; wire.len()];
    local.read_exact(&mut received).unwrap();
    assert_eq!(received, wire);
}

#[test]
fn lan_bridge_ingress_fails_closed_when_image_previews_required() {
    let root = PrivateRoot::new();
    let dir = root.0.join("lan");
    let address = free_address();
    let config = server::LanConfig {
        enabled: true,
        listen: address,
        ..Default::default()
    };
    server::save_config(&dir, &config).unwrap();
    let recorder = IngressRecorder::new(root.socket());
    let _handle = server::start_at(dir.clone(), root.socket()).unwrap();
    until(|| dir.join("cert.pem").is_file());
    until(|| TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok());

    let code = pairing::create_at(&dir, server::now()).unwrap().code;
    let mut peer = Peer::connect(&dir, address, tls::ALPN);
    let proof = pairing::proof(
        &code,
        &peer.reader.exporter(b"crewdesk-pair").unwrap(),
        "ingress-required",
    );
    let result = peer.hello(Auth::Pair {
        device_name: "ingress-required".into(),
        proof,
    });
    assert!(matches!(result.result, HelloResult::Accepted { .. }));

    until(|| !recorder.accepted.lock().unwrap().is_empty());
    let mut local = recorder.accepted.lock().unwrap().remove(0);

    let hello = crew::desktop_protocol::GridHello {
        required_capabilities: vec!["image_previews".into()],
        ..Default::default()
    };
    let hello_json = serde_json::to_vec(&serde_json::json!({
        "Hello": {
            "AttachGrid": hello
        }
    }))
    .unwrap();
    let mut wire = Vec::new();
    wire.extend_from_slice(&(hello_json.len() as u32).to_le_bytes());
    wire.extend_from_slice(&hello_json);

    peer.writer.write_all(&wire).unwrap();

    // The bridge must fail closed: peer connection closes, local receives 0 bytes.
    peer.closed();
    let mut buf = [0u8; 1];
    let n = local.read(&mut buf).unwrap_or(0);
    assert_eq!(
        n, 0,
        "local IPC should have received 0 bytes on fail-closed"
    );
}
