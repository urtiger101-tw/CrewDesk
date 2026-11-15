//! One restart intent, isolated from the desktop event thread.
use crate::desktop_backend::Backend;
use crate::proto::{ClientMsg, Command, ServerMsg, read_msg, write_msg};
use interprocess::local_socket::{Stream, prelude::*};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

pub(super) enum Outcome {
    Started(Backend),
    Failed { message: String, uncertain: bool },
}

pub(super) fn start(
    epoch: String,
    repaint: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<mpsc::Receiver<Outcome>, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().name("crewdesk-hub-restart".into()).spawn(move || {
        let (stop_tx, stop_rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_stop = cancelled.clone();
        let stop_epoch = epoch.clone();
        let spawn = std::thread::Builder::new().name("crewdesk-hub-stop".into()).spawn(move || {
            let result = stop(&stop_epoch, &cancelled_stop);
            let _ = stop_tx.send(result);
        });
        let outcome = if let Err(error) = spawn {
            Outcome::Failed { message: format!("Cannot start Hub stop worker: {error}"), uncertain: false }
        } else {
            match stop_rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Ok(pid)) => match wait_for_absence(pid, &epoch) {
                    Ok(()) => match Backend::new() {
                        Ok(backend) => Outcome::Started(backend),
                        Err(error) => Outcome::Failed { message: format!("Hub stopped but could not be started: {error}"), uncertain: false },
                    },
                    Err(message) => Outcome::Failed { message, uncertain: true },
                },
                Ok(Err((message, uncertain))) => Outcome::Failed { message, uncertain },
                Err(_) => {
                    cancelled.store(true, Ordering::Release);
                    Outcome::Failed { message: "Hub stop timed out; its outcome is unknown. Check the Hub before trying again".into(), uncertain: true }
                }
            }
        };
        let _ = tx.send(outcome);
        if let Some(callback) = repaint { callback(); }
    }).map_err(|error| format!("Cannot start Hub restart worker: {error}"))?;
    Ok(rx)
}

fn request(
    stream: &mut Stream,
    request: crate::api::Request,
) -> Result<crate::api::ApiResult, String> {
    write_msg(stream, &ClientMsg::Hello(Command::Api(request))).map_err(|e| e.to_string())?;
    match read_msg::<ServerMsg>(stream).map_err(|e| e.to_string())? {
        ServerMsg::Api(result) => Ok(result),
        ServerMsg::Error(error) => Err(error),
        _ => Err("unexpected Hub reply".into()),
    }
}

fn stop(epoch: &str, cancelled: &AtomicBool) -> Result<Option<u64>, (String, bool)> {
    let before = |error: String| (error, false);
    crate::brand::cli_executable()
        .map_err(|e| before(format!("Packaged Hub is unavailable: {e}")))?;
    let mut stop_stream =
        crate::ipc::connect().map_err(|e| before(format!("Cannot connect to local Hub: {e}")))?;
    let mut probe =
        crate::ipc::connect().map_err(|e| before(format!("Cannot inspect local Hub: {e}")))?;
    let stop_pid = stop_stream.peer_creds().ok().and_then(|c| c.pid());
    let probe_pid = probe.peer_creds().ok().and_then(|c| c.pid());
    let snapshot = request(&mut probe, crate::api::Request::FederationSnapshot)
        .map_err(|e| before(format!("Cannot inspect local Hub: {e}")))?
        .map_err(|e| before(format!("Cannot inspect local Hub: {}", e.message)))?;
    let crate::api::Reply::Json(snapshot) = snapshot else {
        return Err(before("Invalid Hub identity reply".into()));
    };
    if snapshot.get("epoch").and_then(|v| v.as_str()) != Some(epoch) {
        return Err(before(
            "The local Hub changed; open the confirmation again".into(),
        ));
    }
    let guarded = snapshot.get("restart_stop_guard").and_then(|v| v.as_bool()) == Some(true);
    let stop_request = if guarded {
        crate::api::Request::ServerStopForRestart {
            expected_epoch: epoch.to_owned(),
        }
    } else {
        if stop_pid.is_none() || stop_pid != probe_pid {
            return Err(before(
                "This older Hub cannot be safely identified for restart".into(),
            ));
        }
        crate::api::Request::ServerStop
    };
    if cancelled.load(Ordering::Acquire) {
        return Err(before("Hub restart timed out before stop".into()));
    }
    match request(&mut stop_stream, stop_request) {
        Ok(Ok(_)) => Ok(stop_pid.map(|pid| pid as u64)),
        Ok(Err(error)) => Err((format!("Hub refused to stop: {}", error.message), false)),
        Err(error) => Err((
            format!("Hub stop outcome is unknown: {error}. Check the Hub before retrying"),
            true,
        )),
    }
}

fn wait_for_absence(old_pid: Option<u64>, old_epoch: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (tx, rx) = mpsc::channel();
        let old_epoch = old_epoch.to_owned();
        std::thread::spawn(move || {
            let outcome = crate::ipc::connect().map(|mut stream| {
                let pid = stream.peer_creds().ok().and_then(|creds| creds.pid()).map(|pid| pid as u64);
                if old_pid.is_some() && pid.is_some() && pid != old_pid {
                    matches!(request(&mut stream, crate::api::Request::FederationSnapshot),
                        Ok(Ok(crate::api::Reply::Json(value))) if value.get("epoch").and_then(|v| v.as_str()).is_some_and(|epoch| !epoch.is_empty() && epoch != old_epoch))
                } else { false }
            });
            let _ = tx.send(outcome);
        });
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(Err(error)) if crate::ipc::server_is_absent(&error) => return Ok(()),
            Ok(Err(error)) => {
                return Err(format!("Hub stopped but endpoint check failed: {error}"));
            }
            Ok(Ok(true)) => return Ok(()),
            Ok(Ok(false)) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err("The Hub endpoint probe timed out; check it before retrying".into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Hub endpoint probe failed".into());
            }
        }
        if Instant::now() >= deadline {
            return Err(
                "The old Hub did not release its endpoint; check it before retrying".into(),
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
