//! LAN client fixtures use only loopback TLS and private catalogs; no daemon is contacted.
mod common;
use crew::net::client::{self, LanEndpoint, Machine, MachineKind, RemoteControl, Request, store};
use crew::net::{duplex, proto, tls};
use interprocess::local_socket::{GenericFilePath, GenericNamespaced, Name, Stream, prelude::*};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

struct Root(PathBuf);
static NEXT_ROOT: AtomicUsize = AtomicUsize::new(0);
impl Root {
    fn new() -> Self {
        // pid + process-wide counter: unique within a run without a clock, so parallel tests
        // in the same millisecond cannot collide. A stale directory is skipped, not reused.
        loop {
            let path = std::env::temp_dir().join(format!(
                "crewdesk-client-test-{}-{}",
                std::process::id(),
                NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test root {}: {error}", path.display()),
            }
        }
    }
    fn socket(&self) -> String {
        format!("{}.sock", self.0.file_name().unwrap().to_str().unwrap())
    }
    fn cli(&self, args: &[&str], input: Option<&str>) -> Output {
        let mut cmd = common::command(&self.0);
        cmd.env("CREWDESK_SOCKET", self.socket())
            .env("CREWDESK_LANG", "en")
            .args(args);
        if let Some(input) = input {
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        } else {
            cmd.output().unwrap()
        }
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        if self.0.is_absolute()
            && self.0.parent() == Some(std::env::temp_dir().as_path())
            && self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("crewdesk-client-test-")
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn token() -> String {
    format!("cdt1_{}", "a".repeat(43))
}
#[derive(Clone, Copy)]
enum Mode {
    Api,
    Stall,
    Echo,
    Pair,
}

#[derive(Debug)]
struct Resolver {
    first: Arc<rustls::sign::CertifiedKey>,
    /// Presented from the second handshake on, when set.
    later: Option<Arc<rustls::sign::CertifiedKey>>,
    handshakes: AtomicUsize,
}
impl rustls::server::ResolvesServerCert for Resolver {
    fn resolve(
        &self,
        _: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        match &self.later {
            Some(later) if self.handshakes.fetch_add(1, Ordering::SeqCst) > 0 => {
                Some(later.clone())
            }
            _ => Some(self.first.clone()),
        }
    }
}

struct Hub {
    _root: Root,
    address: SocketAddr,
    hub_id: String,
    pin: String,
    stop: Arc<AtomicBool>,
    seen: Arc<AtomicUsize>,
    finished: Arc<AtomicUsize>,
    worker: Option<JoinHandle<()>>,
}
impl Hub {
    fn new(
        mode: Mode,
        version: &'static rustls::SupportedProtocolVersion,
        bad_signature: bool,
    ) -> Self {
        Self::build(mode, version, bad_signature, false)
    }
    /// A hub whose certificate changes after its first handshake.
    fn changing_certificate() -> Self {
        Self::build(Mode::Pair, &rustls::version::TLS13, false, true)
    }
    fn build(
        mode: Mode,
        version: &'static rustls::SupportedProtocolVersion,
        bad_signature: bool,
        changing: bool,
    ) -> Self {
        let root = Root::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let identity = tls::ensure_identity_at(&root.0.join("lan"), address).unwrap();
        let cert =
            CertificateDer::from_pem_slice(&std::fs::read(root.0.join("lan/cert.pem")).unwrap())
                .unwrap();
        let private = if bad_signature {
            PrivateKeyDer::Pkcs8(rcgen::KeyPair::generate().unwrap().serialize_der().into())
        } else {
            PrivateKeyDer::from_pem_slice(&std::fs::read(root.0.join("lan/key.pem")).unwrap())
                .unwrap()
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let signer = provider.key_provider.load_private_key(private).unwrap();
        let later = changing.then(|| {
            let other = rcgen::KeyPair::generate().unwrap();
            let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()])
                .unwrap()
                .self_signed(&other)
                .unwrap();
            let key = PrivateKeyDer::Pkcs8(other.serialize_der().into());
            Arc::new(rustls::sign::CertifiedKey::new(
                vec![cert.der().clone()],
                provider.key_provider.load_private_key(key).unwrap(),
            ))
        });
        let resolver = Resolver {
            first: Arc::new(rustls::sign::CertifiedKey::new(vec![cert], signer)),
            later,
            handshakes: AtomicUsize::new(0),
        };
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[version])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(resolver));
        config.alpn_protocols = vec![tls::ALPN.to_vec()];
        let config = Arc::new(config);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let seen = Arc::new(AtomicUsize::new(0));
        let requests = seen.clone();
        let finished = Arc::new(AtomicUsize::new(0));
        let completed = finished.clone();
        let hub_id = identity.hub_id.clone();
        let worker = thread::spawn(move || {
            let mut workers = Vec::new();
            while let Ok((mut tcp, _)) = listener.accept() {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                let config = config.clone();
                let hub_id = hub_id.clone();
                let requests = requests.clone();
                let completed = completed.clone();
                workers.push(thread::spawn(move || {
                    tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
                    let result = (|| -> std::io::Result<()> {
                        let mut conn = rustls::Connection::Server(
                            rustls::ServerConnection::new(config).unwrap(),
                        );
                        while conn.is_handshaking() {
                            conn.complete_io(&mut tcp)?;
                        }
                        let (mut reader, mut writer) = duplex::split(conn, tcp);
                        let result = (|| -> std::io::Result<()> {
                            let hello: proto::ClientHello =
                                proto::read_limited(&mut reader, proto::MAX_HANDSHAKE_BYTES)?;
                            let issued = match hello.auth {
                                proto::Auth::Pair { device_name, proof } => {
                                    let expected = crew::net::pairing::proof(
                                        "012345",
                                        &reader.exporter(b"crewdesk-pair")?,
                                        &device_name,
                                    );
                                    assert_eq!(proof, expected);
                                    Some(proto::Issued {
                                        device_id: "ab".repeat(8),
                                        token: token(),
                                    })
                                }
                                proto::Auth::Token {
                                    device_id,
                                    token: got,
                                } => {
                                    assert_eq!(device_id, "ab".repeat(8));
                                    assert_eq!(got, token());
                                    None
                                }
                            };
                            proto::write_msg(
                                &mut writer,
                                &proto::ServerHello {
                                    proto: proto::NET_PROTO,
                                    hub_id,
                                    hub_name: "Fixture".into(),
                                    caps: proto::CAPS.iter().map(|s| (*s).into()).collect(),
                                    result: proto::HelloResult::Accepted { issued },
                                },
                            )?;
                            if matches!(mode, Mode::Pair) {
                                return Ok(());
                            }
                            if matches!(mode, Mode::Echo) {
                                std::io::copy(&mut reader, &mut writer)?;
                            } else {
                                let _: serde_json::Value =
                                    proto::read_limited(&mut reader, 1024 * 1024)?;
                                requests.fetch_add(1, Ordering::SeqCst);
                                if matches!(mode, Mode::Api) {
                                    proto::write_msg(
                                        &mut writer,
                                        &serde_json::json!({"Api":{"Ok":{"Json":{"fixture":"api"}}}}),
                                    )?;
                                } else {
                                    let _ = reader.read(&mut [0]);
                                }
                            }
                            Ok(())
                        })();
                        writer.shutdown();
                        result
                    })();
                    let _ = result;
                    completed.fetch_add(1, Ordering::SeqCst);
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        Self {
            _root: root,
            address,
            hub_id: identity.hub_id,
            pin: identity.fingerprint,
            stop,
            seen,
            finished,
            worker: Some(worker),
        }
    }
    fn machine(&self) -> Machine {
        Machine {
            id: "m1".into(),
            label: "A".into(),
            destination: self.address.to_string(),
            binary: String::new(),
            socket: None,
            ssh_config: None,
            enabled: true,
            kind: MachineKind::Lan,
            lan: Some(LanEndpoint {
                host: "127.0.0.1".into(),
                port: self.address.port(),
                hub_id: self.hub_id.clone(),
            }),
        }
    }
    fn client(&self) -> Root {
        let root = Root::new();
        self.credentials(&root, &self.pin);
        std::fs::write(
            root.0.join("machines.json"),
            serde_json::to_vec(
                &serde_json::json!({"version":2,"next_id":2,"machines":[self.machine()]}),
            )
            .unwrap(),
        )
        .unwrap();
        root
    }
    fn credentials(&self, root: &Root, pin: &str) {
        store::save_at(
            &root.0.join("lan"),
            &self.hub_id,
            store::Credentials {
                fingerprint: pin.into(),
                device_id: "ab".repeat(8),
                token: token(),
            },
        )
        .unwrap();
    }
}
impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        self.worker.take().unwrap().join().unwrap();
    }
}
fn until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !predicate() {
        assert!(Instant::now() < deadline, "fixture deadline exceeded");
        thread::sleep(Duration::from_millis(10));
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

#[test]
fn direct_tls_cli_and_machine_output_do_not_expose_credentials() {
    let hub = Hub::new(Mode::Api, &rustls::version::TLS13, false);
    let client = hub.client();
    let output = client.cli(&["--machine", "A", "api", "snapshot"], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["result"]["fixture"],
        "api"
    );
    let listed = client.cli(&["machine", "list", "--json"], None);
    assert!(listed.status.success());
    assert!(!String::from_utf8_lossy(&listed.stdout).contains(&token()));
    assert!(
        !std::fs::read_to_string(client.0.join("machines.json"))
            .unwrap()
            .contains(&token())
    );
    let removed = client.cli(&["machine", "remove", "A"], None);
    assert!(removed.status.success());
    assert!(store::get_at(&client.0.join("lan"), &hub.hub_id).is_err());
    let catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(client.0.join("machines.json")).unwrap()).unwrap();
    assert_eq!(catalog["version"], 1);
}

#[test]
fn removing_one_alias_retains_credentials_until_the_last_alias_is_removed() {
    let hub = Hub::new(Mode::Api, &rustls::version::TLS13, false);
    let client = hub.client();
    let mut alias = hub.machine();
    alias.id = "m2".into();
    alias.label = "B".into();
    alias.enabled = false;
    std::fs::write(
        client.0.join("machines.json"),
        serde_json::to_vec(&serde_json::json!({
            "version":2,"next_id":3,"machines":[hub.machine(),alias]
        }))
        .unwrap(),
    )
    .unwrap();
    let credentials = std::fs::read(client.0.join("lan/client.json")).unwrap();
    let removed = client.cli(&["machine", "remove", "A"], None);
    assert!(
        removed.status.success(),
        "{}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert_eq!(
        std::fs::read(client.0.join("lan/client.json")).unwrap(),
        credentials
    );
    let catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(client.0.join("machines.json")).unwrap()).unwrap();
    assert_eq!(catalog["version"], 2);
    assert_eq!(catalog["machines"][0]["id"], "m2");
    assert!(
        client
            .cli(&["machine", "enable", "B"], None)
            .status
            .success()
    );
    let request = client.cli(&["--machine", "B", "api", "snapshot"], None);
    assert!(
        request.status.success(),
        "{}",
        String::from_utf8_lossy(&request.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&request.stdout).unwrap()["result"]["fixture"],
        "api"
    );
    assert!(
        client
            .cli(&["machine", "remove", "m2"], None)
            .status
            .success()
    );
    assert!(store::get_at(&client.0.join("lan"), &hub.hub_id).is_err());
    let catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(client.0.join("machines.json")).unwrap()).unwrap();
    assert_eq!(catalog["version"], 1);
    assert_eq!(catalog["machines"].as_array().unwrap().len(), 0);
}

#[test]
fn pin_mismatch_is_hard_failure_and_does_not_update_client_file() {
    let hub = Hub::new(Mode::Api, &rustls::version::TLS13, false);
    let client = hub.client();
    hub.credentials(&client, &format!("sha256:{}", "00".repeat(32)));
    let before = std::fs::read(client.0.join("lan/client.json")).unwrap();
    let error = client::remote_at(
        &client.0.join("lan"),
        &hub.machine(),
        &Request::ApiSnapshot,
        Duration::from_secs(2),
        None,
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("fingerprint changed"));
    assert!(format!("{error:#}").contains("machine remove ID, then machine add lan://HOST:PORT"));
    assert_eq!(
        std::fs::read(client.0.join("lan/client.json")).unwrap(),
        before
    );
}

#[test]
fn both_tls_versions_reject_certificate_verify_signed_by_a_different_key() {
    for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
        let hub = Hub::new(Mode::Api, version, true);
        let client = hub.client();
        let error = client::remote_at(
            &client.0.join("lan"),
            &hub.machine(),
            &Request::ApiSnapshot,
            Duration::from_secs(2),
            None,
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("TLS handshake"));
        assert_eq!(hub.seen.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn noninteractive_pairing_requires_fingerprint_and_reads_code_from_stdin() {
    let hub = Hub::new(Mode::Pair, &rustls::version::TLS13, false);
    let client = Root::new();
    let target = format!("lan://{}", hub.address);
    let denied = client.cli(
        &["machine", "add", &target, "--label", "A", "--code", "-"],
        Some("012345\n"),
    );
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("requires --fingerprint"));
    let output = client.cli(
        &[
            "machine",
            "add",
            &target,
            "--label",
            "A",
            "--code",
            "-",
            "--fingerprint",
            &hub.pin,
        ],
        Some("012345\n"),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!combined.contains("012345"));
    assert!(!combined.contains(&token()));
    assert_eq!(
        store::get_at(&client.0.join("lan"), &hub.hub_id)
            .unwrap()
            .token,
        token()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(client.0.join("lan/client.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn the_pairing_code_may_arrive_after_the_hubs_handshake_deadline() {
    // The fixture hub, like the real one, drops a connection that sends no hello in time (3 s).
    let hub = Hub::new(Mode::Pair, &rustls::version::TLS13, false);
    let client = Root::new();
    let target = format!("lan://{}", hub.address);
    let mut child = common::command(&client.0)
        .env("CREWDESK_SOCKET", client.socket())
        .env("CREWDESK_LANG", "en")
        .args(["machine", "add", &target, "--label", "A", "--code", "-"])
        .args(["--fingerprint", &hub.pin])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // A person reads the code off the other screen.
    thread::sleep(Duration::from_secs(4));
    stdin.write_all(b"012345\n").unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn pairing_fails_when_the_certificate_changes_after_it_was_checked() {
    let hub = Hub::changing_certificate();
    let client = Root::new();
    let target = format!("lan://{}", hub.address);
    let output = client.cli(
        &[
            "machine",
            "add",
            &target,
            "--label",
            "A",
            "--code",
            "-",
            "--fingerprint",
            &hub.pin,
        ],
        Some("012345\n"),
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("fingerprint changed"), "{stderr}");
    assert!(store::get_at(&client.0.join("lan"), &hub.hub_id).is_err());
}

#[test]
fn first_use_pairing_is_pinned_to_the_fingerprint_that_was_confirmed() {
    let hub = Hub::changing_certificate();
    let mut shown = None;
    let error = crew::net::setup::join(
        &format!("lan://{}", hub.address),
        None,
        Some("A"),
        &client::RemoteControl::default(),
        |fingerprint| {
            shown = Some(fingerprint.to_string());
            Ok("012345".into())
        },
    )
    .unwrap_err();
    assert_eq!(shown.as_deref(), Some(hub.pin.as_str()));
    assert!(
        format!("{error:#}").contains("fingerprint changed"),
        "{error:#}"
    );
}

#[test]
fn request_timeout_and_shared_cancel_close_actual_tls_reads() {
    let hub = Hub::new(Mode::Stall, &rustls::version::TLS13, false);
    let client = hub.client();
    let start = Instant::now();
    // Long enough for a debug build to finish the TLS handshake and reach the stalled read.
    assert!(
        client::remote_at(
            &client.0.join("lan"),
            &hub.machine(),
            &Request::ApiSnapshot,
            Duration::from_secs(1),
            None
        )
        .is_err()
    );
    assert!(start.elapsed() < Duration::from_secs(2));
    until(|| hub.finished.load(Ordering::SeqCst) >= 1);
    let control = RemoteControl::default();
    let cancel = control.clone();
    let (tx, rx) = mpsc::channel();
    let workers = (0..2)
        .map(|_| {
            let machine = hub.machine();
            let dir = client.0.join("lan");
            let control = control.clone();
            let tx = tx.clone();
            thread::spawn(move || {
                let result = client::remote_at(
                    &dir,
                    &machine,
                    &Request::ApiSnapshot,
                    Duration::from_secs(20),
                    Some(&control),
                );
                tx.send(result).unwrap();
            })
        })
        .collect::<Vec<_>>();
    until(|| hub.seen.load(Ordering::SeqCst) >= 3);
    cancel.cancel();
    for _ in 0..2 {
        let error = rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("cancel"));
    }
    until(|| hub.finished.load(Ordering::SeqCst) >= 3);
    for worker in workers {
        worker.join().unwrap();
    }
}

#[test]
fn cancelling_preauthentication_returns_while_tcp_peer_withholds_tls_and_stays_open() {
    let client = Root::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let machine = Machine {
        id: "m1".into(),
        label: "Quiet TLS peer".into(),
        destination: address.to_string(),
        binary: String::new(),
        socket: None,
        ssh_config: None,
        enabled: true,
        kind: MachineKind::Lan,
        lan: Some(LanEndpoint {
            host: "127.0.0.1".into(),
            port: address.port(),
            hub_id: "ab".repeat(16),
        }),
    };
    store::save_at(
        &client.0.join("lan"),
        &"ab".repeat(16),
        store::Credentials {
            fingerprint: format!("sha256:{}", "00".repeat(32)),
            device_id: "ab".repeat(8),
            token: token(),
        },
    )
    .unwrap();
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let peer = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        accepted_tx.send(()).unwrap();
        // The peer deliberately sends no TLS bytes and stays open until the API
        // has returned. A response or peer-side close cannot release its read.
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(tcp);
    });
    let control = RemoteControl::default();
    let cancel = control.clone();
    let dir = client.0.join("lan");
    let (done_tx, done_rx) = mpsc::channel();
    let request = thread::spawn(move || {
        let result = client::remote_at(
            &dir,
            &machine,
            &Request::ApiSnapshot,
            Duration::from_secs(20),
            Some(&control),
        );
        done_tx.send(result).unwrap();
    });
    accepted_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    cancel.cancel();
    let result = done_rx.recv_timeout(Duration::from_secs(3));
    let elapsed = start.elapsed();
    release_tx.send(()).unwrap();
    peer.join().unwrap();
    request.join().unwrap();
    assert!(elapsed < Duration::from_secs(3));
    assert!(result.unwrap().unwrap_err().to_string().contains("cancel"));
}

#[test]
fn credential_debug_and_invalid_file_errors_do_not_echo_tokens() {
    let client = Root::new();
    let credentials = store::Credentials {
        fingerprint: format!("sha256:{}", "00".repeat(32)),
        device_id: "ab".repeat(8),
        token: token(),
    };
    assert!(!format!("{credentials:?}").contains(&token()));
    std::fs::create_dir_all(client.0.join("lan")).unwrap();
    let contents = format!("{{\"secret-token\":\"{}\"}}", token());
    std::fs::write(client.0.join("lan/client.json"), &contents).unwrap();
    let error = store::get_at(&client.0.join("lan"), &"ab".repeat(16)).unwrap_err();
    assert!(!error.to_string().contains(&token()));
    assert_eq!(
        std::fs::read_to_string(client.0.join("lan/client.json")).unwrap(),
        contents
    );
}

#[test]
fn relay_connections_are_independent_and_offline_hub_closes_local_client() {
    let hub = Hub::new(Mode::Echo, &rustls::version::TLS13, false);
    let client = hub.client();
    let endpoint =
        client::relay::endpoint_at(client.0.join("machines.json"), client.0.join("lan"), "m1")
            .unwrap();
    assert_eq!(
        client::relay::endpoint_at(client.0.join("machines.json"), client.0.join("lan"), "m1")
            .unwrap(),
        endpoint
    );
    let first = Stream::connect(local_name(&endpoint)).unwrap();
    let second = Stream::connect(local_name(&endpoint)).unwrap();
    (&first).write_all(b"first").unwrap();
    (&second).write_all(b"second").unwrap();
    let mut one = [0; 5];
    let mut two = [0; 6];
    (&first).read_exact(&mut one).unwrap();
    (&second).read_exact(&mut two).unwrap();
    assert_eq!(&one, b"first");
    assert_eq!(&two, b"second");
    drop(first);
    (&second).write_all(b"alive!").unwrap();
    (&second).read_exact(&mut two).unwrap();
    assert_eq!(&two, b"alive!");
    drop(second);
    until(|| hub.finished.load(Ordering::SeqCst) >= 2);
    drop(hub);
    let offline = Stream::connect(local_name(&endpoint)).unwrap();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = tx.send((&offline).read(&mut [0]));
    });
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Ok(0) | Err(_)
    ));
    worker.join().unwrap();
}

#[test]
fn lan_tui_attach_reports_desktop_alternative_before_terminal_check() {
    let hub = Hub::new(Mode::Api, &rustls::version::TLS13, false);
    let client = hub.client();
    let output = client.cli(&["machine", "attach", "A"], None);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("use the CrewDesk desktop app"));
}
