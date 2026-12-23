//! Local socket naming: named pipes on Windows, abstract/unix sockets elsewhere.
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, Stream, prelude::*,
};
use std::io;
#[cfg(test)]
use std::{sync::mpsc, time::Duration};

/// Endpoint name: CREWDESK_SOCKET, or the private per-user CrewDesk endpoint.
pub fn base_name() -> String {
    crate::brand::env_os("SOCKET")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(unset_base_name)
}

/// Endpoint used when CREWDESK_SOCKET is unset. Production resolves the real per-user endpoint.
#[cfg(not(test))]
fn unset_base_name() -> String {
    default_base_name()
}

/// Unit tests never fall through to the real user's socket: each test process gets its own
/// endpoint, and `configure_child` exports that name to any child the test spawns.
#[cfg(test)]
fn unset_base_name() -> String {
    format!("crewdesk-unit-{}.sock", std::process::id())
}

/// Default endpoint name for this user.
pub fn default_base_name() -> String {
    format!("crewdesk-{}.sock", user())
}

/// Deliberately unserved by CrewDesk. Children export this to legacy binaries.
pub(crate) fn guard_base_name() -> String {
    format!("crewdesk-guard-{}.sock", user())
}

fn user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "default".into())
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect()
}

pub(crate) fn validate_base_name(base: &str) -> io::Result<()> {
    if !base.starts_with("crewdesk-")
        // Windows pipe names are case-insensitive; reserve the same namespace everywhere.
        || base.to_ascii_lowercase().starts_with("crewdesk-guard-")
        || !base.ends_with(".sock")
        || base.len() > 160
        || base.len() <= "crewdesk-.sock".len()
        || !base.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "CREWDESK_SOCKET must be a crewdesk-*.sock filename outside the reserved crewdesk-guard-* namespace",
        ));
    }
    Ok(())
}

fn name_for(base: &str) -> io::Result<Name<'static>> {
    validate_base_name(base)?;
    if GenericNamespaced::is_supported() {
        base.to_owned().to_ns_name::<GenericNamespaced>()
    } else {
        std::env::temp_dir()
            .join(base)
            .to_fs_name::<GenericFilePath>()
    }
}

pub(crate) fn connect_named(base: &str) -> io::Result<Stream> {
    Stream::connect(name_for(base)?)
}

pub fn connect() -> io::Result<Stream> {
    connect_named(&base_name())
}

/// Only a missing/refused endpoint permits automatic server creation.
pub(crate) fn server_is_absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

pub(crate) fn connection_error(socket: &str, error: &io::Error) -> crate::api::ApiError {
    let (code, message) = if error.kind() == io::ErrorKind::InvalidInput {
        ("invalid_argument", error.to_string())
    } else if error.kind() == io::ErrorKind::PermissionDenied {
        (
            "ipc_permission_denied",
            format!(
                "access denied connecting to Crew socket '{socket}'; the server may be running ({error})"
            ),
        )
    } else if server_is_absent(error) {
        (
            "server_not_running",
            format!("no server running on Crew socket '{socket}' ({error})"),
        )
    } else {
        (
            "transport_error",
            format!("cannot connect to Crew socket '{socket}' ({error})"),
        )
    };
    crate::api::ApiError::new(code, message)
}

/// How long a liveness probe waits for its connect. A connect to a busy named pipe waits in the
/// OS without a timeout, so a probe that has not returned by then counts as live.
#[cfg(test)]
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);

/// True when a server accepts connections on the endpoint `base`. A missing or stale endpoint is
/// not live. Any other connect error (a busy pipe, say) and a connect that does not return within
/// `PROBE_TIMEOUT` count as live, so state is never migrated out from under a server that may
/// still be running.
#[cfg(test)]
fn endpoint_is_live(base: &str) -> bool {
    let (tx, rx) = mpsc::channel();
    let base = base.to_owned();
    // The connect runs on its own thread so the probe can give up. A thread left blocked after
    // the timeout is leaked on purpose: it holds no state, and it ends when the pipe frees up or
    // the process exits.
    std::thread::spawn(move || {
        let outcome = connect_named(&base).map(|_stream| ());
        let _ = tx.send(outcome);
    });
    match rx.recv_timeout(PROBE_TIMEOUT) {
        Ok(Ok(())) => true,
        Ok(Err(e)) => !server_is_absent(&e),
        Err(_) => true,
    }
}

pub fn listen() -> io::Result<interprocess::local_socket::Listener> {
    ListenerOptions::new()
        .name(name_for(&base_name())?)
        .try_overwrite(true)
        .create_sync()
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Only absence can trigger autostart. A denied connection must keep its
        /// own diagnostic even when endpoint names differ (854ce6e).
        #[test]
        fn prop_ipc_classifies_startup_errors(
            socket in "crew-[a-z0-9]{1,16}\\.sock",
            (kind, code) in prop::sample::select(vec![
                (io::ErrorKind::NotFound, "server_not_running"),
                (io::ErrorKind::ConnectionRefused, "server_not_running"),
                (io::ErrorKind::PermissionDenied, "ipc_permission_denied"),
                (io::ErrorKind::TimedOut, "transport_error"),
                (io::ErrorKind::BrokenPipe, "transport_error"),
            ]),
        ) {
            let error = io::Error::from(kind);
            let diagnostic = connection_error(&socket, &error);
            prop_assert_eq!(diagnostic.code, code);
            prop_assert_eq!(server_is_absent(&error), code == "server_not_running");
            prop_assert!(diagnostic.message.contains(&socket));
        }
    }

    #[test]
    fn connect_failures_distinguish_absence_permission_and_transport() {
        for (kind, code, may_start) in [
            (io::ErrorKind::NotFound, "server_not_running", true),
            (io::ErrorKind::ConnectionRefused, "server_not_running", true),
            (
                io::ErrorKind::PermissionDenied,
                "ipc_permission_denied",
                false,
            ),
            (io::ErrorKind::TimedOut, "transport_error", false),
            (io::ErrorKind::InvalidInput, "invalid_argument", false),
        ] {
            let error = io::Error::from(kind);
            let result = connection_error("crew-test.sock", &error);
            assert_eq!(result.code, code);
            if kind != io::ErrorKind::InvalidInput {
                assert!(result.message.contains("crew-test.sock"));
            }
            assert_eq!(server_is_absent(&error), may_start);
            if kind == io::ErrorKind::PermissionDenied {
                assert!(result.message.contains("may be running"));
            }
        }
        #[cfg(windows)]
        for (raw, code) in [(2, "server_not_running"), (5, "ipc_permission_denied")] {
            assert_eq!(
                connection_error("test", &io::Error::from_raw_os_error(raw)).code,
                code
            );
        }
        #[cfg(unix)]
        for raw in [libc::EACCES, libc::EPERM] {
            assert_eq!(
                connection_error("test", &io::Error::from_raw_os_error(raw)).code,
                "ipc_permission_denied"
            );
        }
    }

    #[test]
    fn default_endpoint_is_crewdesk_named() {
        let name = default_base_name();
        assert!(
            name.starts_with("crewdesk-") && name.ends_with(".sock"),
            "{name}"
        );
        assert!(validate_base_name(&name).is_ok());
    }

    #[test]
    fn original_guard_and_full_pipe_names_are_refused_before_ipc() {
        for name in [
            "crew-eda.sock",
            "tmuxlike-eda.sock",
            "crewdesk-guard-user.sock",
            r"\\.\pipe\crew-eda.sock",
            r"\\.\pipe\crewdesk-private.sock",
            "../crewdesk-test.sock",
            "",
        ] {
            assert_eq!(
                name_for(name).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{name}"
            );
        }
    }

    #[test]
    fn guard_namespace_is_reserved_case_insensitively() {
        for name in [
            "crewdesk-GUARD-user.sock",
            "crewdesk-GuArD-User.sock",
            "crewdesk-guard-USER.sock",
            "CREWDESK-GUARD-user.sock",
        ] {
            assert_eq!(
                validate_base_name(name).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{name}"
            );
        }
        assert!(validate_base_name("crewdesk-private-Guard.sock").is_ok());
    }

    #[test]
    fn endpoint_is_live_only_while_a_listener_holds_it() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let base = format!("crewdesk-probe-test-{}-{nanos}.sock", std::process::id());
        assert!(!endpoint_is_live(&base), "nothing listens yet");
        let listener = ListenerOptions::new()
            .name(name_for(&base).unwrap())
            .create_sync()
            .unwrap();
        assert!(endpoint_is_live(&base), "a listener is live");
        drop(listener);
        assert!(!endpoint_is_live(&base), "a closed endpoint is not live");
    }

    /// interprocess keeps one free pipe instance after each accept. Two clients that are never
    /// accepted use up the free instances, and a plain connect then waits on the busy pipe. The
    /// probe must answer "live" within its timeout instead of waiting with it.
    #[cfg(windows)]
    #[test]
    fn busy_endpoint_probe_returns_live_without_blocking() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let base = format!(
            "crewdesk-busy-probe-test-{}-{nanos}.sock",
            std::process::id()
        );
        let listener = ListenerOptions::new()
            .name(name_for(&base).unwrap())
            .create_sync()
            .unwrap();
        let first = connect_named(&base).unwrap();
        let _accepted = listener.accept().unwrap();
        let second = connect_named(&base).unwrap();
        // Precondition: a plain connect really waits on this busy pipe.
        let (tx, rx) = mpsc::channel();
        let plain_name = base.clone();
        std::thread::spawn(move || {
            let _ = tx.send(connect_named(&plain_name).map(|_| ()));
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "a plain connect must still be waiting on the busy pipe"
        );
        let started = std::time::Instant::now();
        assert!(endpoint_is_live(&base), "a busy endpoint is live");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the probe must not wait for the busy pipe"
        );
        drop((first, second));
    }
}
