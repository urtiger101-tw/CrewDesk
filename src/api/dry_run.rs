//! `--dry-run` for destructive requests: resolve the target with the same lookup and errors as
//! the real handler, then describe what would happen. A plan records no event, marks nothing
//! dirty and holds no reservation past the call.
//!
//! Reply: `{"dry_run": true, "would": {...}}`. Pane, tab and workspace close report
//! `{"close": [pane...], "closes_tab", "closes_workspace"}` (each pane with its agent and
//! state), worktree remove `{"remove": {path, branch, branch_deleted}}` and server stop the
//! counts it would end. Every plan also reports `stops_server`: true when the hub would exit
//! afterwards (server stop, or a close that ends the last workspace). Any other request is
//! `invalid_argument`.
use super::{ApiError, ApiResult, Reply, Request, lock, pane_id_str};
use crate::server::{Shared, State};
use crate::workspace::{Request as WorkspaceRequest, tab_id_str, workspace_id_str};
use serde_json::{Value, json};

const SUPPORTED: &str =
    "--dry-run supports pane close, tab close, workspace close, worktree remove and server stop";

pub fn plan(shared: &Shared, inner: Request) -> ApiResult {
    let mut would = match inner {
        Request::PaneClose { pane } => {
            let st = lock(shared);
            // The lookup of `pane close`.
            let pid = super::pane::resolve_pane(&st, Some(pane))?;
            // `pane_exited`: a lone pane takes its tab, and a last tab its workspace.
            let (closes_tab, closes_workspace) =
                st.locate(pid).map_or((false, false), |(si, wi)| {
                    let s = &st.sessions[si];
                    let lone = matches!(s.windows[wi].layout, crate::layout::Node::Leaf(_));
                    (lone, lone && s.windows.len() == 1)
                });
            json!({
                "close": panes(&st, [pid]),
                "closes_tab": closes_tab,
                "closes_workspace": closes_workspace,
                "stops_server": closes_workspace && last_workspace(&st),
            })
        }
        Request::Workspace(WorkspaceRequest::TabClose {
            tab,
            workspace,
            current,
        }) => {
            // `tab get` resolves with the lookup and errors of `tab close`.
            let found = match crate::workspace::handle(
                shared,
                WorkspaceRequest::TabGet {
                    tab: Some(tab.clone()),
                    workspace,
                    current,
                },
            )? {
                Reply::Json(found) => found,
                Reply::Text(_) => return Err(ApiError::new("internal", "unexpected tab reply")),
            };
            let st = lock(shared);
            let (si, wi) = found["tab"]["tab_id"]
                .as_str()
                .and_then(|id| {
                    st.sessions.iter().enumerate().find_map(|(si, s)| {
                        let wi = s.windows.iter().position(|w| tab_id_str(w.id) == id)?;
                        Some((si, wi))
                    })
                })
                .ok_or_else(|| ApiError::new("tab_not_found", format!("tab not found: {tab}")))?;
            let s = &st.sessions[si];
            json!({
                "close": panes(&st, s.windows[wi].panes()),
                "closes_tab": true,
                "closes_workspace": s.windows.len() == 1,
                "stops_server": s.windows.len() == 1 && last_workspace(&st),
            })
        }
        Request::Workspace(WorkspaceRequest::WorkspaceClose { workspace }) => {
            let st = lock(shared);
            let si = crate::workspace::workspace_index(&st, &workspace)?;
            let s = &st.sessions[si];
            json!({
                "close": panes(&st, s.windows.iter().flat_map(|w| w.panes())),
                "closes_tab": !s.windows.is_empty(),
                "closes_workspace": true,
                "stops_server": last_workspace(&st),
            })
        }
        Request::Worktree(req @ crate::worktree::Request::Remove { .. }) => {
            crate::worktree::plan_remove(shared, req)?
        }
        // `prepare_server_stop` has no refusal for a plain stop; a dry run skips its save.
        Request::ServerStop => {
            let st = lock(shared);
            json!({
                "stop": true,
                "sessions": st.sessions.len(),
                "panes": st.panes.len(),
                "agents": st.panes.values()
                    .filter(|p| p.agent.is_some() || p.detected_agent.is_some())
                    .count(),
                "clients": st.clients.len(),
                "saves_snapshot": st.cfg.persist,
                "stops_server": true,
            })
        }
        _ => return Err(ApiError::invalid(SUPPORTED)),
    };
    // Worktree removal never closes a workspace.
    if let Some(would) = would.as_object_mut() {
        would.entry("stops_server").or_insert(false.into());
    }
    Ok(Reply::Json(json!({"dry_run": true, "would": would})))
}

/// Whether the workspace being closed is the hub's only one: once no session is left, the
/// render tick exits the daemon (`server.rs`).
fn last_workspace(st: &State) -> bool {
    st.sessions.len() == 1
}

/// The panes a close would end, each with its agent and state. Orphan leaves are skipped.
fn panes(st: &State, pids: impl IntoIterator<Item = usize>) -> Vec<Value> {
    pids.into_iter()
        .filter_map(|pid| {
            let p = st.panes.get(&pid)?;
            let (si, wi) = st.locate(pid)?;
            let s = &st.sessions[si];
            Some(json!({
                "pane_id": pane_id_str(pid),
                "workspace_id": workspace_id_str(s.id),
                "tab_id": tab_id_str(s.windows[wi].id),
                "label": p.label,
                "agent": p.agent.as_ref().map(|a| a.agent.as_str()),
                "agent_name": p.agent.as_ref().and_then(|a| a.name.as_deref()),
                "detected_agent": p.detected_agent,
                "state": super::agent::status(p, &st.cfg).as_str(),
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::sync::{Arc, Mutex};

    /// `Request` as a daemon that predates dry runs knows it (a sample of its variants; serde's
    /// externally tagged enums reject every name they do not list).
    #[derive(Deserialize, Debug)]
    #[allow(dead_code)]
    enum PreDryRunRequest {
        ServerStop,
        PaneClose { pane: usize },
        Workspace(Value),
        Worktree(Value),
    }

    #[test]
    fn older_daemons_reject_the_variant_instead_of_executing() {
        let request = Request::DryRun(Box::new(Request::PaneClose { pane: 3 }));
        let wire = serde_json::to_value(&request).unwrap();
        assert_eq!(wire, json!({"DryRun": {"PaneClose": {"pane": 3}}}));
        assert_eq!(
            serde_json::from_value::<Request>(wire.clone()).unwrap(),
            request
        );
        let error = serde_json::from_value::<PreDryRunRequest>(wire).unwrap_err();
        assert!(
            error.to_string().contains("unknown variant `DryRun`"),
            "{error}"
        );
        // Why not a field: unknown fields are ignored, so an old daemon would close the pane.
        let field = json!({"PaneClose": {"pane": 3, "dry_run": true}});
        assert_eq!(
            serde_json::from_value::<Request>(field).unwrap(),
            Request::PaneClose { pane: 3 }
        );
        // The whole client hello fails to parse too, so no request reaches a handler.
        let hello = crate::proto::ClientMsg::Hello(crate::proto::Command::Api(Request::DryRun(
            Box::new(Request::ServerStop),
        )));
        let hello = serde_json::to_value(&hello).unwrap();
        let api = &hello["Hello"]["Api"];
        assert_eq!(api, &json!({"DryRun": "ServerStop"}));
        assert!(serde_json::from_value::<PreDryRunRequest>(api.clone()).is_err());
    }

    fn hub(names: &[&str]) -> Shared {
        let mut st = crate::server::test_state();
        for (i, name) in names.iter().enumerate() {
            let mut s = crate::server::test_session(name, 80, 24, i + 1);
            s.id = i + 1;
            s.windows[0].id = i + 1;
            st.sessions.push(s);
        }
        Arc::new(Mutex::new(st))
    }

    fn latest_cursor(shared: &Shared) -> Value {
        let read = crate::events::Request::Read {
            after: 0,
            limit: 512,
            epoch: None,
            timeout_ms: 0,
            kinds: Vec::new(),
            pane: None,
        };
        let Reply::Json(v) = crate::events::handle(shared, read).unwrap() else {
            panic!("expected JSON events");
        };
        v["latest_cursor"].clone()
    }

    fn code(result: ApiResult) -> String {
        result.unwrap_err().code
    }

    #[test]
    fn missing_targets_fail_with_the_real_error_codes() {
        let shared = hub(&["only"]);
        let tab = |tab: &str| {
            Request::Workspace(WorkspaceRequest::TabClose {
                tab: tab.into(),
                workspace: None,
                current: None,
            })
        };
        let workspace = |w: &str| {
            Request::Workspace(WorkspaceRequest::WorkspaceClose {
                workspace: w.into(),
            })
        };
        for (real, expected) in [
            (Request::PaneClose { pane: 99 }, "pane_not_found"),
            (tab("t99"), "tab_not_found"),
            (workspace("w99"), "workspace_not_found"),
            (workspace("missing"), "workspace_not_found"),
        ] {
            let dry = code(plan(&shared, real.clone()));
            assert_eq!(dry, expected, "{real:?}");
            // The real handler refuses the same target before changing anything.
            assert_eq!(
                code(super::super::handle(&shared, real.clone())),
                dry,
                "{real:?}"
            );
        }
        assert_eq!(lock(&shared).sessions.len(), 1);
    }

    #[test]
    fn unsupported_requests_are_invalid_arguments() {
        let shared = hub(&["only"]);
        for inner in [
            Request::PaneGet { pane: 1 },
            Request::ServerStopForRestart {
                expected_epoch: "x".into(),
            },
            Request::DryRun(Box::new(Request::ServerStop)),
            Request::Worktree(crate::worktree::Request::List { repo: ".".into() }),
            Request::Workspace(WorkspaceRequest::WorkspaceFocus {
                workspace: "w1".into(),
            }),
        ] {
            assert_eq!(
                code(super::super::handle(
                    &shared,
                    Request::DryRun(Box::new(inner.clone()))
                )),
                "invalid_argument",
                "{inner:?}"
            );
        }
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Closing any chosen workspace would stop the daemon precisely when it
        /// is the last workspace. Reading the plan leaves the topology intact (33c7104).
        #[test]
        fn prop_dry_run_predicts_last_workspace_without_a_mutation(
            count in 1usize..10,
            offset in 0usize..10,
        ) {
            let names: Vec<_> = (0..count).map(|i| format!("workspace-{i}")).collect();
            let refs: Vec<_> = names.iter().map(String::as_str).collect();
            let shared = hub(&refs);
            let request = Request::Workspace(WorkspaceRequest::WorkspaceClose {
                workspace: format!("w{}", offset % count + 1),
            });
            let Reply::Json(reply) = plan(&shared, request).unwrap() else {
                unreachable!("expected JSON plan");
            };
            prop_assert_eq!(&reply["would"]["stops_server"], &Value::Bool(count == 1));
            let actual: Vec<_> = lock(&shared).sessions.iter().map(|s| s.name.clone()).collect();
            prop_assert_eq!(actual, names);
        }
    }

    #[test]
    fn closing_the_last_workspace_reports_that_the_server_stops() {
        let shared = hub(&["only"]);
        let dry = |inner| match plan(&shared, inner) {
            Ok(Reply::Json(v)) => v["would"].clone(),
            other => panic!("{other:?}"),
        };
        let workspace = dry(Request::Workspace(WorkspaceRequest::WorkspaceClose {
            workspace: "w1".into(),
        }));
        assert_eq!(workspace["stops_server"], true, "{workspace}");
        let tab = dry(Request::Workspace(WorkspaceRequest::TabClose {
            tab: "t1".into(),
            workspace: Some("only".into()),
            current: None,
        }));
        assert_eq!(tab["closes_workspace"], true, "{tab}");
        assert_eq!(tab["stops_server"], true, "{tab}");
        assert_eq!(dry(Request::ServerStop)["stops_server"], true);
        assert_eq!(lock(&shared).sessions.len(), 1);
    }

    #[test]
    fn plans_change_nothing_and_record_no_event() {
        let shared = hub(&["first", "second"]);
        let before = latest_cursor(&shared);
        let dry = |inner| match super::super::handle(&shared, Request::DryRun(Box::new(inner))) {
            Ok(Reply::Json(v)) => v,
            other => panic!("{other:?}"),
        };
        let stop = dry(Request::ServerStop);
        assert_eq!(stop["dry_run"], true);
        assert_eq!(stop["would"]["sessions"], 2);
        assert_eq!(stop["would"]["panes"], 0);
        assert_eq!(stop["would"]["agents"], 0);
        assert_eq!(stop["would"]["stops_server"], true);
        let closed = dry(Request::Workspace(WorkspaceRequest::WorkspaceClose {
            workspace: "w2".into(),
        }));
        assert_eq!(
            closed["would"],
            json!({"close": [], "closes_tab": true, "closes_workspace": true, "stops_server": false})
        );
        let tab = dry(Request::Workspace(WorkspaceRequest::TabClose {
            tab: "t1".into(),
            workspace: Some("first".into()),
            current: None,
        }));
        assert_eq!(tab["would"]["closes_tab"], true);
        assert_eq!(tab["would"]["closes_workspace"], true);
        assert_eq!(
            tab["would"]["stops_server"], false,
            "another workspace remains"
        );
        assert_eq!(latest_cursor(&shared), before);
        let st = lock(&shared);
        assert_eq!(st.sessions.len(), 2);
        assert!(!st.dirty);
        assert!(st.removing_worktrees.is_empty());
    }
}
