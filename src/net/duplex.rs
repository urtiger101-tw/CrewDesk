//! Blocking TLS halves. TCP reads never hold the TLS state lock; outbound records
//! are drained under that lock and sent after releasing it, so full duplex cannot
//! deadlock when both peers fill their socket send buffers.
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct Shared {
    conn: Mutex<rustls::Connection>,
    tcp: TcpStream,
    send: Mutex<()>,
    closed: AtomicBool,
    #[cfg(test)]
    reads: std::sync::atomic::AtomicUsize,
}

pub struct TlsReader {
    shared: Arc<Shared>,
}

#[derive(Clone)]
pub struct TlsWriter {
    shared: Arc<Shared>,
}

pub fn split(conn: rustls::Connection, tcp: TcpStream) -> (TlsReader, TlsWriter) {
    let shared = Arc::new(Shared {
        conn: Mutex::new(conn),
        tcp,
        send: Mutex::new(()),
        closed: AtomicBool::new(false),
        #[cfg(test)]
        reads: std::sync::atomic::AtomicUsize::new(0),
    });
    (
        TlsReader {
            shared: shared.clone(),
        },
        TlsWriter { shared },
    )
}

impl Shared {
    fn flush(&self, blocking: bool) -> io::Result<()> {
        let _send = if blocking {
            self.send
                .lock()
                .map_err(|_| io::Error::other("TLS send lock poisoned"))?
        } else {
            match self.send.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
                Err(_) => return Err(io::Error::other("TLS send lock poisoned")),
            }
        };
        loop {
            let mut bytes = Vec::new();
            let mut conn = self
                .conn
                .lock()
                .map_err(|_| io::Error::other("TLS state lock poisoned"))?;
            while conn.wants_write() {
                conn.write_tls(&mut bytes)?;
            }
            drop(conn);
            if bytes.is_empty() {
                return Ok(());
            }
            (&self.tcp).write_all(&bytes)?;
        }
    }
}

impl TlsReader {
    pub fn exporter(&self, label: &[u8]) -> io::Result<[u8; 32]> {
        self.shared
            .conn
            .lock()
            .map_err(|_| io::Error::other("TLS state lock poisoned"))?
            .export_keying_material([0; 32], label, None)
            .map_err(io::Error::other)
    }

    pub fn peer_cert_sha256(&self) -> Option<String> {
        let conn = self.shared.conn.lock().ok()?;
        conn.peer_certificates()?
            .first()
            .map(|cert| super::proto::fingerprint(cert))
    }
}

impl Read for TlsReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.shared.closed.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "TLS connection closed",
                ));
            }
            {
                let mut conn = self
                    .shared
                    .conn
                    .lock()
                    .map_err(|_| io::Error::other("TLS state lock poisoned"))?;
                match conn.reader().read(buf) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    result => return result,
                }
            }
            self.shared.flush(false)?;
            let mut encrypted = [0; 16384];
            #[cfg(test)]
            self.shared
                .reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let count = (&self.shared.tcp).read(&mut encrypted)?;
            let mut conn = self
                .shared
                .conn
                .lock()
                .map_err(|_| io::Error::other("TLS state lock poisoned"))?;
            let mut input = &encrypted[..count];
            // Also feed an empty read to rustls on transport EOF, preserving its
            // distinction between close_notify and a truncated TLS connection.
            loop {
                conn.read_tls(&mut input)?;
                let result = conn.process_new_packets().map_err(io::Error::other);
                if let Err(error) = result {
                    drop(conn);
                    let _ = self.shared.flush(false);
                    return Err(error);
                }
                if input.is_empty() {
                    break;
                }
            }
            drop(conn);
            self.shared.flush(false)?;
        }
    }
}

impl Write for TlsWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let count = {
            let mut conn = self
                .shared
                .conn
                .lock()
                .map_err(|_| io::Error::other("TLS state lock poisoned"))?;
            conn.writer().write(&buf[..buf.len().min(16384)])?
        };
        self.shared.flush(true)?;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.shared.flush(true)
    }
}

impl TlsWriter {
    /// Wake blocked I/O even if a peer has stopped receiving outbound records.
    pub fn shutdown(&self) {
        self.shared.closed.store(true, Ordering::Release);
        if let Ok(_send) = self.shared.send.try_lock()
            && let Ok(mut conn) = self.shared.conn.try_lock()
        {
            conn.send_close_notify();
            let _ = self
                .shared
                .tcp
                .set_write_timeout(Some(std::time::Duration::from_millis(100)));
            while conn.wants_write() {
                if conn.write_tls(&mut &self.shared.tcp).is_err() {
                    break;
                }
            }
        }
        let _ = self.shared.tcp.shutdown(Shutdown::Both);
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            // SAFETY: Shared retains the original socket for both halves. Cancelling
            // its pending recv/write wakes Windows I/O that shutdown alone leaves
            // blocked; a duplicated socket handle does not target the same requests.
            unsafe {
                windows_sys::Win32::System::IO::CancelIoEx(
                    self.shared.tcp.as_raw_socket() as windows_sys::Win32::Foundation::HANDLE,
                    std::ptr::null(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::Duration;

    fn pair() -> ((TlsReader, TlsWriter), (TlsReader, TlsWriter)) {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.cert.der().clone()).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
        let client = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            tcp.set_write_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut conn = rustls::Connection::Server(
                rustls::ServerConnection::new(Arc::new(server)).unwrap(),
            );
            conn.complete_io(&mut tcp).unwrap();
            tx.send(split(conn, tcp)).ok();
        });
        let mut tcp = TcpStream::connect(address).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        tcp.set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut conn = rustls::Connection::Client(
            rustls::ClientConnection::new(Arc::new(client), "localhost".try_into().unwrap())
                .unwrap(),
        );
        conn.complete_io(&mut tcp).unwrap();
        (
            split(conn, tcp),
            rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        )
    }

    #[test]
    fn simultaneous_saturated_transfer_and_shutdown() {
        const BYTES: usize = 16 * 1024 * 1024;
        let ((mut ar, mut aw), (mut br, mut bw)) = pair();
        assert_eq!(
            ar.exporter(b"crewdesk-pair").unwrap(),
            br.exporter(b"crewdesk-pair").unwrap()
        );
        assert!(ar.peer_cert_sha256().unwrap().starts_with("sha256:"));
        let (tx, rx) = mpsc::channel();
        for (mut writer, byte) in [(aw.clone(), 17), (bw.clone(), 83)] {
            std::thread::spawn(move || writer.write_all(&vec![byte; BYTES]).unwrap());
        }
        std::thread::sleep(Duration::from_millis(200));
        let tx_b = tx.clone();
        std::thread::spawn(move || {
            let mut bytes = vec![0; BYTES];
            ar.read_exact(&mut bytes).unwrap();
            assert!(bytes.iter().all(|b| *b == 83));
            tx_b.send(()).unwrap();
            let mut eof = [0];
            assert_eq!(ar.read(&mut eof).unwrap(), 0);
            tx_b.send(()).unwrap();
        });
        let mut bytes = vec![0; BYTES];
        br.read_exact(&mut bytes).unwrap();
        assert!(bytes.iter().all(|b| *b == 17));
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        bw.flush().unwrap();
        bw.shutdown();
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        aw.flush().ok();
        aw.shutdown();
    }

    #[test]
    fn own_shutdown_cancels_an_already_blocked_reader() {
        let ((mut reader, writer), (_peer_reader, peer_writer)) = pair();
        reader
            .shared
            .tcp
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            tx.send(reader.read(&mut [0])).unwrap();
        });
        std::thread::sleep(Duration::from_millis(150));
        let started = std::time::Instant::now();
        writer.shutdown();
        let result = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("own shutdown must wake the blocked reader");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(
            !matches!(result, Err(ref error) if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))
        );
        peer_writer.shutdown();
    }

    #[test]
    fn idle_reader_blocks_without_polling_and_shutdown_wakes_it() {
        let ((mut reader, writer), (mut peer_reader, peer_writer)) = pair();
        let shared = reader.shared.clone();
        let peer_shared = peer_reader.shared.clone();
        let (tx, rx) = mpsc::channel();
        let (peer_tx, peer_rx) = mpsc::channel();
        std::thread::spawn(move || {
            peer_tx.send(peer_reader.read(&mut [0])).unwrap();
        });
        std::thread::spawn(move || {
            tx.send(reader.read(&mut [0])).unwrap();
        });
        std::thread::sleep(Duration::from_millis(150));
        let before = shared.reads.load(std::sync::atomic::Ordering::Relaxed);
        let peer_before = peer_shared.reads.load(std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(1));
        assert!(before > 0);
        assert!(peer_before > 0);
        assert_eq!(
            peer_before,
            peer_shared.reads.load(std::sync::atomic::Ordering::Relaxed)
        );
        assert!(peer_rx.try_recv().is_err());
        assert_eq!(
            before,
            shared.reads.load(std::sync::atomic::Ordering::Relaxed)
        );
        assert!(rx.try_recv().is_err());
        peer_writer.shutdown();
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap(), 0);
        writer.shutdown();
        assert!(peer_rx.recv_timeout(Duration::from_secs(2)).is_ok());
    }
}
