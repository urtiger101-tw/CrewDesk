//! Per-pane, opt-in quota compaction. Hook reports never wait for terminal I/O.
use crate::api::{ApiError, ApiResult, Reply, Status, lock};
use crate::server::{Shared, State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::io::Write;
#[cfg(test)]
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Enable {
        pane: usize,
        token: String,
        process_id: u32,
    },
    Disable {
        pane: usize,
        token: String,
    },
    Status {
        pane: usize,
    },
    Report {
        pane: usize,
        token: String,
        session_id: String,
        used_percentage: f64,
        resets_at: u64,
        observed_at_ms: u64,
    },
    PostCompact {
        pane: usize,
        token: String,
        session_id: String,
    },
    Observe {
        pane: usize,
        token: String,
        session_id: String,
        observed_at_ms: u64,
    },
}

#[derive(Clone)]
pub(crate) struct Sample {
    pub session_id: String,
    pub resets_at: u64,
    pub used_percentage: f64,
    pub eligible: bool,
    pub input_enter: Option<u64>,
}

pub(crate) struct Registration {
    pub token: String,
    process_id: u32,
    identity: crate::process_tree::Identity,
    pub sample: Option<Sample>,
    pub stage: &'static str,
    pub worker: bool,
    pub enter_session: Option<String>,
    pub post_compact: bool,
    pub attempted: Option<(String, u64)>,
    pub session: Option<String>,
    pub session_changed: bool,
}

#[derive(Default)]
pub(crate) struct Store {
    pub panes: HashMap<usize, Registration>,
    #[cfg(test)]
    pub claim_dir: Option<PathBuf>,
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn valid_session(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

pub(crate) fn ready(st: &State, pane: usize, token: &str, sample: &Sample) -> bool {
    let Some(registration) = st.claude_compact.panes.get(&pane) else {
        return false;
    };
    let Some(p) = st.panes.get(&pane) else {
        return false;
    };
    registration.token == token
        && !registration.session_changed
        && !st.guard.is_blocked(pane)
        && registration.sample.as_ref().is_some_and(|current| {
            current.session_id == sample.session_id
                && current.resets_at == sample.resets_at
                && current.eligible
        })
        && sample.resets_at > now()
        && p.copy.is_none()
        && p.writer.last_enter() == sample.input_enter
        && p.host_lost.is_none()
        && !p
            .agent
            .as_ref()
            .is_some_and(|a| a.state == Status::Blocked || a.agent != "claude")
        && p.detected_agent
            .as_ref()
            .is_some_and(|d| d.agent == "claude" && d.process_id == registration.process_id)
        && crate::process_tree::capture(registration.process_id).as_ref()
            == Some(&registration.identity)
}

/// A create-new marker survives a daemon restart and serializes all concurrent reports.
pub(crate) fn claim(st: &State, sample: &Sample) -> Result<bool, ApiError> {
    #[cfg(test)]
    let path = st
        .claude_compact
        .claim_dir
        .clone()
        .unwrap_or(crate::brand::paths()?.home.join("claude-compact"));
    #[cfg(not(test))]
    let path = {
        let _ = st;
        crate::brand::paths()?.home.join("claude-compact")
    };
    std::fs::create_dir_all(&path).map_err(|e| ApiError::new("claim_failed", e.to_string()))?;
    let file = path.join(format!("{}-{}", sample.session_id, sample.resets_at));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(file)
    {
        Ok(mut file) => {
            file.write_all(b"attempted\n")
                .and_then(|()| file.sync_all())
                .map_err(|e| ApiError::new("claim_failed", e.to_string()))?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(ApiError::new("claim_failed", e.to_string())),
    }
}

pub(crate) fn handle(shared: &Shared, request: Request) -> ApiResult {
    let mut st = lock(shared);
    match request {
        Request::Enable {
            pane,
            token,
            process_id,
        } => {
            if token.len() < 32
                || token.len() > 256
                || !token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            {
                return Err(ApiError::invalid("invalid integration token"));
            }
            if !st.panes.contains_key(&pane) {
                return Err(ApiError::pane_not_found(pane));
            }
            let identity = crate::process_tree::capture(process_id).ok_or_else(|| {
                ApiError::new(
                    "process_unavailable",
                    "cannot verify the Claude process identity on this platform",
                )
            })?;
            st.claude_compact.panes.insert(
                pane,
                Registration {
                    token,
                    process_id,
                    identity,
                    sample: None,
                    stage: "enabled",
                    worker: false,
                    enter_session: None,
                    post_compact: false,
                    attempted: None,
                    session: None,
                    session_changed: false,
                },
            );
            Ok(Reply::Json(json!({"enabled": true, "status": "enabled"})))
        }
        Request::Status { pane } => {
            if !st.panes.contains_key(&pane) {
                return Err(ApiError::pane_not_found(pane));
            }
            let registration = st.claude_compact.panes.get(&pane);
            Ok(Reply::Json(match registration {
                Some(r) => {
                    json!({"enabled": true, "status": r.stage, "used_percentage": r.sample.as_ref().map(|s| s.used_percentage), "resets_at": r.sample.as_ref().map(|s| s.resets_at), "post_compact_observed": r.post_compact})
                }
                None => json!({"enabled": false, "status": "disabled"}),
            }))
        }
        Request::Disable { pane, token } => {
            if st
                .claude_compact
                .panes
                .get(&pane)
                .is_none_or(|r| r.token != token)
            {
                return Err(ApiError::new(
                    "invalid_token",
                    "integration is not registered for this token",
                ));
            }
            st.claude_compact.panes.remove(&pane);
            Ok(Reply::Json(json!({"enabled": false, "status": "disabled"})))
        }
        Request::Report {
            pane,
            token,
            session_id,
            used_percentage,
            resets_at,
            observed_at_ms,
        } => {
            let input_enter = st.panes.get(&pane).and_then(|p| p.writer.last_enter());
            let input_enter_ms = st.panes.get(&pane).and_then(|p| p.writer.last_enter_ms());
            let Some(r) = st
                .claude_compact
                .panes
                .get_mut(&pane)
                .filter(|r| r.token == token)
            else {
                return Err(ApiError::new(
                    "invalid_token",
                    "integration is not registered for this token",
                ));
            };
            if !valid_session(&session_id)
                || !used_percentage.is_finite()
                || !(0.0..=100.0).contains(&used_percentage)
                || resets_at <= now()
                || resets_at > now().saturating_add(5 * 60 * 60 + 60)
                || observed_at_ms == 0
                || observed_at_ms > now_ms().saturating_add(1000)
            {
                return Err(ApiError::invalid("invalid five-hour quota sample"));
            }
            if input_enter_ms.is_some_and(|time| observed_at_ms <= time) {
                return Ok(Reply::Json(
                    json!({"accepted": false, "reason": "stale_input"}),
                ));
            }
            if r.session_changed
                || r.session
                    .as_ref()
                    .is_some_and(|session| session != &session_id)
            {
                r.session_changed = true;
                r.sample = None;
                r.stage = "session_changed";
                return Ok(Reply::Json(
                    json!({"accepted": false, "reason": "session_changed"}),
                ));
            }
            r.session.get_or_insert_with(|| session_id.clone());
            if r.sample
                .as_ref()
                .is_some_and(|old| old.session_id == session_id && old.resets_at > resets_at)
            {
                return Ok(Reply::Json(
                    json!({"accepted": false, "reason": "stale_window"}),
                ));
            }
            let attempted = r
                .attempted
                .as_ref()
                .is_some_and(|(session, reset)| session == &session_id && *reset == resets_at);
            let eligible = used_percentage >= 95.0
                || r.sample.as_ref().is_some_and(|old| {
                    old.session_id == session_id && old.resets_at == resets_at && old.eligible
                });
            r.sample = Some(Sample {
                session_id,
                resets_at,
                used_percentage,
                eligible,
                input_enter,
            });
            if attempted {
                return Ok(Reply::Json(json!({"accepted": true})));
            }
            if !eligible {
                r.stage = "below_threshold";
            } else if !r.worker {
                r.worker = true;
                r.stage = "waiting_for_composer";
                let shared = shared.clone();
                std::thread::spawn(move || {
                    loop {
                        if crate::api::pane::submit::submit_claude_compact(&shared, pane, &token) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                });
            }
            Ok(Reply::Json(json!({"accepted": true})))
        }
        Request::Observe {
            pane,
            token,
            session_id,
            observed_at_ms,
        } => {
            if !valid_session(&session_id) {
                return Err(ApiError::invalid("invalid session id"));
            }
            if observed_at_ms == 0 || observed_at_ms > now_ms().saturating_add(1000) {
                return Err(ApiError::invalid("invalid observation time"));
            }
            if st
                .panes
                .get(&pane)
                .and_then(|p| p.writer.last_enter_ms())
                .is_some_and(|time| observed_at_ms <= time)
            {
                return Ok(Reply::Json(
                    json!({"accepted": false, "reason": "stale_input"}),
                ));
            }
            let Some(r) = st
                .claude_compact
                .panes
                .get_mut(&pane)
                .filter(|r| r.token == token)
            else {
                return Err(ApiError::new(
                    "invalid_token",
                    "integration is not registered for this token",
                ));
            };
            if r.session_changed
                || r.session
                    .as_ref()
                    .is_some_and(|session| session != &session_id)
            {
                r.session_changed = true;
                r.sample = None;
                r.stage = "session_changed";
                return Ok(Reply::Json(
                    json!({"accepted": false, "reason": "session_changed"}),
                ));
            }
            r.session.get_or_insert(session_id);
            Ok(Reply::Json(json!({"accepted": true})))
        }
        Request::PostCompact {
            pane,
            token,
            session_id,
        } => {
            let Some(r) = st
                .claude_compact
                .panes
                .get_mut(&pane)
                .filter(|r| r.token == token)
            else {
                return Err(ApiError::new(
                    "invalid_token",
                    "integration is not registered for this token",
                ));
            };
            if r.enter_session.as_deref() == Some(session_id.as_str()) {
                r.post_compact = true;
            }
            Ok(Reply::Json(json!({"accepted": true})))
        }
    }
}

#[cfg(all(test, windows))]
pub(crate) fn fixture(st: &mut State, pane: usize, directory: PathBuf) -> String {
    let token = "test_token_012345678901234567890123456789".to_owned();
    let pid = std::process::id();
    st.claude_compact.claim_dir = Some(directory);
    st.claude_compact.panes.insert(
        pane,
        Registration {
            token: token.clone(),
            process_id: pid,
            identity: crate::process_tree::capture(pid).unwrap(),
            sample: Some(Sample {
                session_id: "session-1".into(),
                resets_at: now() + 300,
                used_percentage: 95.0,
                eligible: true,
                input_enter: None,
            }),
            stage: "waiting_for_composer",
            worker: true,
            enter_session: None,
            post_compact: false,
            attempted: None,
            session: Some("session-1".into()),
            session_changed: false,
        },
    );
    let p = st.panes.get_mut(&pane).unwrap();
    p.copy = None;
    p.detected_agent = Some(crate::agent_detection::Detection {
        agent: "claude".into(),
        process_id: pid,
        executable: "fixture".into(),
        evidence: "test",
    });
    token
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn threshold_validation_and_durable_claims_are_scoped_to_session_and_window() {
        let (mut st, _, _) = crate::server::mock_pane_state();
        let directory =
            std::env::temp_dir().join(format!("crewdesk-compact-{}-{}", std::process::id(), now()));
        let token = fixture(&mut st, 9, directory.clone());
        let registration = st.claude_compact.panes.get_mut(&9).unwrap();
        registration.sample = None;
        registration.worker = false;
        let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
        let report = |used_percentage, resets_at| Request::Report {
            pane: 9,
            token: token.clone(),
            session_id: "session-1".into(),
            used_percentage,
            resets_at,
            observed_at_ms: now_ms(),
        };
        assert!(handle(&shared, report(94.9, now() + 300)).is_ok());
        assert_eq!(
            lock(&shared).claude_compact.panes[&9].stage,
            "below_threshold"
        );
        assert!(handle(&shared, report(95.0, now() - 1)).is_err());
        assert!(handle(&shared, report(f64::NAN, now() + 300)).is_err());
        assert!(handle(&shared, report(101.0, now() + 300)).is_err());
        let post = |session: &str| Request::PostCompact {
            pane: 9,
            token: token.clone(),
            session_id: session.into(),
        };
        handle(&shared, post("session-1")).unwrap();
        assert!(!lock(&shared).claude_compact.panes[&9].post_compact);
        lock(&shared)
            .claude_compact
            .panes
            .get_mut(&9)
            .unwrap()
            .enter_session = Some("session-1".into());
        handle(&shared, post("other-session")).unwrap();
        assert!(!lock(&shared).claude_compact.panes[&9].post_compact);
        handle(&shared, post("session-1")).unwrap();
        assert!(lock(&shared).claude_compact.panes[&9].post_compact);
        let sample = Sample {
            session_id: "session-1".into(),
            resets_at: now() + 300,
            used_percentage: 95.0,
            eligible: true,
            input_enter: None,
        };
        let st = lock(&shared);
        assert!(claim(&st, &sample).unwrap());
        assert!(!claim(&st, &sample).unwrap());
        let mut restarted = crate::server::test_state();
        restarted.claude_compact.claim_dir = Some(directory.clone());
        assert!(!claim(&restarted, &sample).unwrap());
        assert!(
            claim(
                &st,
                &Sample {
                    resets_at: sample.resets_at + 1,
                    ..sample
                }
            )
            .unwrap()
        );
        drop(st);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn stale_input_observations_and_session_switches_cannot_drive_old_sample() {
        let (mut st, _, _) = crate::server::mock_pane_state();
        let directory = std::env::temp_dir().join(format!(
            "crewdesk-compact-session-{}-{}",
            std::process::id(),
            now()
        ));
        let token = fixture(&mut st, 9, directory);
        let reset = st.claude_compact.panes[&9]
            .sample
            .as_ref()
            .unwrap()
            .resets_at;
        let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
        let before = now_ms();
        let receipt = lock(&shared).write_pane_checked(9, b"\r").unwrap();
        receipt.wait_timeout(Duration::from_secs(2)).unwrap();
        let report = |observed_at_ms| Request::Report {
            pane: 9,
            token: token.clone(),
            session_id: "session-1".into(),
            used_percentage: 94.9,
            resets_at: reset,
            observed_at_ms,
        };
        let Reply::Json(stale) = handle(&shared, report(before)).unwrap() else {
            panic!("expected JSON")
        };
        assert_eq!(stale["reason"], "stale_input");
        std::thread::sleep(Duration::from_millis(2));
        handle(&shared, report(now_ms())).unwrap();
        assert!(
            lock(&shared).claude_compact.panes[&9]
                .sample
                .as_ref()
                .unwrap()
                .eligible
        );
        let result = handle(
            &shared,
            Request::Observe {
                pane: 9,
                token: token.clone(),
                session_id: "session-2".into(),
                observed_at_ms: now_ms(),
            },
        )
        .unwrap();
        let Reply::Json(result) = result else {
            panic!("expected JSON")
        };
        assert_eq!(result["reason"], "session_changed");
        let st = lock(&shared);
        assert!(st.claude_compact.panes[&9].sample.is_none());
        assert!(st.claude_compact.panes[&9].session_changed);
    }
}
