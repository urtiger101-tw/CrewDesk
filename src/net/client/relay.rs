//! One blocking local IPC listener per saved LAN machine in this process.
use super::{RemoteControl, authenticated_at};
use anyhow::{Context, Result};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Stream, prelude::*,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

type Endpoints = HashMap<(PathBuf, String), String>;
static ENDPOINTS: OnceLock<Mutex<Endpoints>> = OnceLock::new();

pub fn endpoint(machine_id: &str) -> Result<String> {
    endpoint_at(
        crate::remote::store::path()?,
        super::super::paths::lan_dir()?,
        machine_id,
    )
}

pub fn endpoint_at(catalog_path: PathBuf, lan_dir: PathBuf, machine_id: &str) -> Result<String> {
    let catalog = crate::remote::store::load(&catalog_path)?;
    let machine = catalog.select(machine_id, true)?;
    if machine.kind != super::MachineKind::Lan {
        anyhow::bail!("relay requires a LAN machine");
    }
    let key = (catalog_path.clone(), machine.id.clone());
    let mut endpoints = ENDPOINTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| anyhow::anyhow!("LAN relay unavailable"))?;
    if let Some(name) = endpoints.get(&key) {
        return Ok(name.clone());
    }
    let name = format!(
        "crewdesk-lan-{}-{}-{}.sock",
        machine.id,
        std::process::id(),
        super::super::devices::random_hex::<8>()?
    );
    crate::ipc::validate_base_name(&name)?;
    let socket_name = if GenericNamespaced::is_supported() {
        name.clone().to_ns_name::<GenericNamespaced>()?
    } else {
        std::env::temp_dir()
            .join(&name)
            .to_fs_name::<GenericFilePath>()?
    };
    let listener = ListenerOptions::new()
        .name(socket_name)
        .create_sync()
        .context("create LAN relay")?;
    let id = machine.id.clone();
    std::thread::Builder::new()
        .name("crewdesk-lan-relay".into())
        .spawn(move || {
            for accepted in listener.incoming() {
                let Ok(local) = accepted else {
                    break;
                };
                let path = catalog_path.clone();
                let dir = lan_dir.clone();
                let id = id.clone();
                let _ = std::thread::Builder::new()
                    .name("crewdesk-lan-forward".into())
                    .spawn(move || {
                        let local = Arc::new(local);
                        let result = crate::remote::store::load(&path)
                            .and_then(|catalog| Ok(catalog.select(&id, true)?.clone()));
                        if let Ok(machine) = result {
                            let _ = forward(local.clone(), &machine, &dir);
                        }
                        cancel_local(&local);
                    });
            }
        })?;
    endpoints.insert(key, name.clone());
    Ok(name)
}

fn cancel_local(stream: &Stream) {
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        let Stream::NamedPipe(pipe) = stream;
        // SAFETY: the Arc retained by both copy workers owns this live pipe handle.
        unsafe {
            windows_sys::Win32::System::IO::CancelIoEx(
                pipe.as_handle().as_raw_handle(),
                std::ptr::null(),
            );
        }
    }
    #[cfg(unix)]
    {
        use std::os::fd::{AsFd, AsRawFd};
        let Stream::UdSocket(socket) = stream;
        // SAFETY: shutdown does not close or transfer the retained stream descriptor.
        unsafe {
            libc::shutdown(socket.as_fd().as_raw_fd(), libc::SHUT_RDWR);
        }
    }
}

fn forward(local: Arc<Stream>, machine: &super::Machine, dir: &std::path::Path) -> Result<()> {
    let control = RemoteControl::default();
    let result = (|| -> Result<()> {
        let connection = authenticated_at(
            machine,
            dir,
            super::super::proto::HANDSHAKE_TIMEOUT,
            &control,
        )?;
        connection.tcp.set_read_timeout(None)?;
        connection.tcp.set_write_timeout(None)?;
        let mut reader = connection.reader;
        let mut writer = connection.writer;
        let shutdown = writer.clone();
        let upstream_local = local.clone();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("crewdesk-lan-upstream".into())
            .spawn(move || {
                let _ = std::io::copy(&mut &*upstream_local, &mut writer);
                writer.shutdown();
                cancel_local(&upstream_local);
                let _ = tx.send(());
            })?;
        let _ = std::io::copy(&mut reader, &mut &*local);
        shutdown.shutdown();
        // Only the shutdown path retries cancellation: an I/O can start just after
        // CancelIoEx. Connected, idle relays block in I/O without polling.
        loop {
            cancel_local(&local);
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        let _ = worker.join();
        Ok(())
    })();
    control.cancel();
    result
}
