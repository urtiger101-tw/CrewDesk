//! Layout requests: split, focus, zoom, rename and close.
use super::{pane_reply, resolve_pane, unexpected};
use crate::api::{
    ApiError, ApiResult, Direction, LABEL_MAX, Reply, Request, ZoomMode, clean_text, lock,
    pane_id_str,
};
use crate::layout::{Dir, Move, neighbor};
use crate::server::{Shared, SplitOptions, State, Window};
use serde_json::json;

pub(super) fn layout_op(shared: &Shared, req: Request) -> ApiResult {
    match req {
        Request::PaneAutoFocus { pane, enabled } => {
            let mut st = lock(shared);
            let pid = resolve_pane(&st, Some(pane))?;
            st.panes.get_mut(&pid).unwrap().auto_focus_disabled = !enabled;
            st.autofocus_update(std::time::Instant::now());
            st.mark_dirty();
            pane_reply(&st, pid)
        }
        Request::PaneSwap { pane, target } => {
            let mut st = lock(shared);
            let source = resolve_pane(&st, Some(pane))?;
            let target = resolve_pane(&st, Some(target))?;
            let swapped = st.swap_panes(source, target).map_err(ApiError::invalid)?;
            Ok(Reply::Json(json!({
                "swapped": swapped,
                "panes": [crate::api::pane_json(&st, source), crate::api::pane_json(&st, target)],
            })))
        }
        Request::PaneSplit {
            pane,
            direction,
            ratio,
            cwd,
            focus,
            command,
            profile,
            account,
            no_account,
        } => split(
            shared,
            SplitRequest {
                pane,
                direction,
                ratio,
                cwd,
                focus,
                command,
                profile,
                account,
                no_account,
            },
        ),
        Request::PaneFocus { pane } => focus(shared, pane),
        Request::PaneFocusDirection { pane, direction } => focus_direction(shared, pane, direction),
        Request::PaneZoom { pane, mode } => zoom(shared, pane, mode),
        Request::PaneLayout {
            layout,
            pane,
            window,
            session,
        } => {
            let mut st = lock(shared);
            let caller = if session.is_none() {
                pane.map(|pid| st.locate(pid).ok_or_else(|| ApiError::pane_not_found(pid)))
                    .transpose()?
            } else {
                None
            };
            let si = match session.as_deref() {
                Some(name) => st.sidx(name).ok_or_else(|| {
                    ApiError::new("session_not_found", format!("session not found: {name}"))
                })?,
                None => match caller {
                    Some((si, _)) => si,
                    None => st.target_session(None).map_err(ApiError::invalid)?,
                },
            };
            let wi = window
                .or(caller.map(|(_, wi)| wi))
                .unwrap_or(st.sessions[si].active);
            if wi >= st.sessions[si].windows.len() {
                return Err(ApiError::new(
                    "window_not_found",
                    format!("window not found: {wi}"),
                ));
            }
            let changed = st.select_layout(si, wi, layout);
            let w = &st.sessions[si].windows[wi];
            Ok(Reply::Json(json!({
                "session": st.sessions[si].name, "window": wi, "layout": layout.name(),
                "changed": changed, "active_pane": pane_id_str(w.active), "zoomed": w.zoomed,
                "panes": w.panes().into_iter().filter_map(|id| crate::api::pane_json(&st, id)).collect::<Vec<_>>(),
            })))
        }
        Request::PaneRename { pane, label } => rename(shared, pane, label),
        Request::PaneClose { pane } => close(shared, pane),
        other => Err(unexpected(&other)),
    }
}

/// herdr splits go right or down only; the new pane is always the second child.
fn split_dir(direction: Direction) -> Result<Dir, ApiError> {
    match direction {
        Direction::Right => Ok(Dir::H),
        Direction::Down => Ok(Dir::V),
        Direction::Left | Direction::Up => {
            Err(ApiError::invalid("split direction must be right or down"))
        }
    }
}

/// herdr `--ratio` is the share of the NEW pane; `split_pane` takes the share of the existing one.
fn existing_share(ratio: Option<f32>) -> Result<Option<f32>, ApiError> {
    match ratio {
        None => Ok(None),
        Some(r) if r > 0.0 && r < 1.0 => Ok(Some(1.0 - r)),
        Some(r) => Err(ApiError::invalid(format!(
            "ratio must be between 0 and 1 exclusive, got {r}"
        ))),
    }
}

struct SplitRequest {
    pane: Option<usize>,
    direction: Direction,
    ratio: Option<f32>,
    cwd: Option<String>,
    focus: bool,
    command: Option<String>,
    profile: Option<String>,
    account: Option<String>,
    no_account: bool,
}

fn split(shared: &Shared, request: SplitRequest) -> ApiResult {
    let SplitRequest {
        pane,
        direction,
        ratio,
        cwd,
        focus,
        command,
        profile,
        account,
        no_account,
    } = request;
    let dir = split_dir(direction)?;
    let share = existing_share(ratio)?;
    crate::workspace::check_command(command.as_deref())?;
    if profile.is_some() && command.is_some() {
        return Err(ApiError::invalid(
            "--command and --profile are mutually exclusive",
        ));
    }
    if account.is_some() && no_account {
        return Err(ApiError::invalid(
            "--account and --no-account are mutually exclusive",
        ));
    }
    if let Some(name) = account.as_deref() {
        crate::account::require(name)?;
    }
    let mut command = command;
    let mut cwd = cwd;
    let _plugin_paths = crate::server::plugin_paths::prepare();
    let (reply, new_id, native_startup) = {
        let mut st = lock(shared);
        let pid = resolve_pane(&st, pane)?;
        let mut profile_env = None;
        if let Some(name) = profile.as_deref() {
            let resolved =
                crate::profile::resolve(&st, name, Default::default(), command.as_deref(), cwd)?;
            command = Some(resolved.command);
            cwd = resolved.cwd;
            profile_env = Some(resolved.env);
        }
        // The command runs in the new pane (typed in, or passed as the shell's startup argv),
        // so it must clear the pause-all check and the command rules before anything is created.
        if let Some(command) = command.as_deref() {
            crate::guard::admit_startup_command(
                &mut st,
                Some(pid),
                command,
                "pane split --command",
            )?;
        }
        let shell = crate::workspace::startup_shell(&st, command.as_deref())?;
        let native_startup = shell.is_some();
        let previous = st.shared_workspace_id();
        let new_id = st
            .split_pane(
                shared,
                pid,
                dir,
                SplitOptions {
                    env: Default::default(),
                    ratio: share,
                    cwd,
                    focus,
                    shell,
                    profile,
                    profile_env,
                    account,
                    no_account,
                },
            )
            .map_err(|e| ApiError::new("spawn_failed", format!("{e:#}")))?;
        if focus && let Some((si, _)) = st.locate(new_id) {
            st.follow_workspace(previous, si);
        }
        st.mark_dirty();
        (pane_reply(&st, new_id)?, new_id, native_startup)
    };
    if !native_startup && let Some(command) = command {
        super::submit(shared, new_id, &command, 30)?;
    }
    Ok(reply)
}

fn focus(shared: &Shared, pane: usize) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_pane(&st, Some(pane))?;
    st.focus_pane_following(pid);
    st.mark_dirty();
    pane_reply(&st, pid)
}

fn move_of(direction: Direction) -> Move {
    match direction {
        Direction::Left => Move::Left,
        Direction::Right => Move::Right,
        Direction::Up => Move::Up,
        Direction::Down => Move::Down,
    }
}

fn neighbor_pane(st: &State, pid: usize, mv: Move) -> Result<usize, ApiError> {
    let (si, wi) = st
        .locate(pid)
        .ok_or_else(|| ApiError::pane_not_found(pid))?;
    let s = &st.sessions[si];
    let rects = st.visible_rects(s, &s.windows[wi]);
    neighbor(&rects, pid, mv).ok_or_else(|| {
        ApiError::new(
            "no_neighbor",
            format!("no pane {mv:?} of {}", pane_id_str(pid)),
        )
    })
}

fn focus_direction(shared: &Shared, pane: Option<usize>, direction: Direction) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_pane(&st, pane)?;
    let target = neighbor_pane(&st, pid, move_of(direction))?;
    st.focus_pane_following(target);
    st.mark_dirty();
    pane_reply(&st, target)
}

/// Apply a zoom request to one window. Zooming a single-pane window is a no-op flag-wise.
fn apply_zoom(w: &mut Window, pid: usize, mode: ZoomMode) {
    let on = match mode {
        ZoomMode::On => true,
        ZoomMode::Off => false,
        ZoomMode::Toggle => !w.zoomed,
    };
    if !on {
        w.zoomed = false;
        return;
    }
    w.active = pid;
    w.zoomed = w.panes().len() > 1;
}

fn zoom(shared: &Shared, pane: Option<usize>, mode: ZoomMode) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_pane(&st, pane)?;
    let (si, wi) = st
        .locate(pid)
        .ok_or_else(|| ApiError::pane_not_found(pid))?;
    apply_zoom(&mut st.sessions[si].windows[wi], pid, mode);
    st.relayout(si);
    st.mark_dirty();
    pane_reply(&st, pid)
}

/// Pane label: control characters stripped, trimmed and capped; empty means no label.
fn normalize_label(label: Option<&str>) -> Option<String> {
    label.and_then(|s| clean_text(s, LABEL_MAX))
}

fn rename(shared: &Shared, pane: usize, label: Option<String>) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_pane(&st, Some(pane))?;
    let p = st
        .panes
        .get_mut(&pid)
        .ok_or_else(|| ApiError::pane_not_found(pid))?;
    p.label = normalize_label(label.as_deref());
    st.relayout_pane(pid);
    pane_reply(&st, pid)
}

fn close(shared: &Shared, pane: usize) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_pane(&st, Some(pane))?;
    st.kill_pane(pid);
    st.mark_dirty();
    Ok(Reply::Json(json!({ "closed": pane_id_str(pid) })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Node;

    #[test]
    fn split_direction_and_ratio_mapping() {
        assert_eq!(split_dir(Direction::Right).unwrap(), Dir::H);
        assert_eq!(split_dir(Direction::Down).unwrap(), Dir::V);
        assert_eq!(
            split_dir(Direction::Left).unwrap_err().code,
            "invalid_argument"
        );
        assert_eq!(existing_share(None).unwrap(), None);
        assert_eq!(existing_share(Some(0.25)).unwrap(), Some(0.75));
        for bad in [0.0, 1.0, -0.5, 1.5, f32::NAN] {
            let err = existing_share(Some(bad)).unwrap_err();
            assert_eq!(err.code, "invalid_argument");
        }
    }

    #[test]
    fn creation_commands_reach_new_panes_on_server_paths() {
        use crate::server::{test_client, test_state};
        use crate::workspace;
        use std::collections::BTreeMap;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let mut state = test_state();
        state.cfg.shell = Some(
            if cfg!(windows) {
                "cmd.exe /D /Q"
            } else {
                "/bin/sh"
            }
            .into(),
        );
        let shared = Arc::new(Mutex::new(state));
        workspace::handle(
            &shared,
            workspace::Request::WorkspaceCreate {
                name: Some("p2-test".into()),
                cwd: Some(std::env::temp_dir().to_string_lossy().into_owned()),
                env: BTreeMap::new(),
                command: None,
                profile: None,
                account: None,
                focus: true,
            },
        )
        .unwrap();
        let original = lock(&shared).active_pane(0);
        let bad = layout_op(
            &shared,
            Request::PaneSplit {
                pane: Some(original),
                direction: Direction::Right,
                ratio: None,
                cwd: None,
                focus: false,
                command: Some(" ".into()),
                profile: None,
                account: None,
                no_account: false,
            },
        )
        .unwrap_err();
        assert_eq!(bad.code, "invalid_argument");
        assert_eq!(lock(&shared).sessions[0].windows[0].panes().len(), 1);

        let command = |suffix: &str| {
            if cfg!(windows) {
                format!("echo P2_{suffix}")
            } else {
                format!("printf 'P2_%s\\n' '{suffix}'")
            }
        };
        let reply = layout_op(
            &shared,
            Request::PaneSplit {
                pane: Some(original),
                direction: Direction::Right,
                ratio: None,
                cwd: None,
                focus: false,
                command: Some(command("API_815")),
                profile: None,
                account: None,
                no_account: false,
            },
        )
        .unwrap();
        let Reply::Json(value) = reply else {
            panic!("expected pane JSON")
        };
        let api_id = crate::api::parse_pane_id(value["pane"]["pane_id"].as_str().unwrap()).unwrap();
        assert_ne!(api_id, original);
        assert_eq!(lock(&shared).active_pane(0), original);

        let mut created = vec![(api_id, "P2_API_815")];
        {
            let mut st = lock(&shared);
            st.clients.insert(100, test_client("p2-test"));
            for (name, suffix, expected) in [
                ("new-window", "WINDOW_815", "P2_WINDOW_815"),
                ("split-window", "SPLIT_815", "P2_SPLIT_815"),
            ] {
                let line = [name, "--command", &command(suffix)]
                    .map(crate::commands::quote)
                    .join(" ");
                st.exec(&shared, 100, crate::commands::parse(&line).unwrap())
                    .unwrap();
                created.push((st.active_pane(0), expected));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut outputs;
        loop {
            {
                let st = lock(&shared);
                outputs = created
                    .iter()
                    .map(|(id, _)| {
                        st.panes
                            .get(id)
                            .map(|p| p.parser.screen().contents())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>();
            }
            if created
                .iter()
                .zip(&outputs)
                .all(|((_, expected), output)| output.contains(expected))
                || Instant::now() >= deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        lock(&shared).kill_session(0);
        for ((_, expected), output) in created.iter().zip(&outputs) {
            assert!(
                output.contains(expected),
                "missing {expected:?} in {output:?}"
            );
        }
    }

    #[test]
    fn zoom_on_toggle_off() {
        let mut w = Window {
            id: 1,
            name: String::new(),
            manual_name: false,
            layout: Node::Split {
                dir: Dir::H,
                ratio: 0.5,
                a: Box::new(Node::Leaf(1)),
                b: Box::new(Node::Leaf(2)),
            },
            active: 1,
            zoomed: false,
            layout_preset: None,
        };
        apply_zoom(&mut w, 2, ZoomMode::On);
        assert!(w.zoomed);
        assert_eq!(w.active, 2);
        apply_zoom(&mut w, 2, ZoomMode::Toggle);
        assert!(!w.zoomed);
        apply_zoom(&mut w, 1, ZoomMode::On);
        apply_zoom(&mut w, 1, ZoomMode::Off);
        assert!(!w.zoomed);
    }

    #[test]
    fn zoom_single_pane_window_stays_unzoomed() {
        let mut w = Window {
            id: 1,
            name: String::new(),
            manual_name: false,
            layout: Node::Leaf(7),
            active: 7,
            zoomed: false,
            layout_preset: None,
        };
        apply_zoom(&mut w, 7, ZoomMode::On);
        assert!(!w.zoomed);
    }

    #[test]
    fn label_is_cleaned_capped_and_empty_clears() {
        assert_eq!(normalize_label(Some("  api  ")), Some("api".into()));
        assert_eq!(normalize_label(Some("a\u{1b}b\n")), Some("ab".into()));
        assert_eq!(normalize_label(Some("   ")), None);
        assert_eq!(normalize_label(None), None);
        let long = "x".repeat(200);
        assert_eq!(
            normalize_label(Some(&long)).unwrap().chars().count(),
            LABEL_MAX
        );
    }
}
