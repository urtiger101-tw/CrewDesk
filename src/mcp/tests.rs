use super::tools::{READ_CAP, cap_tail};
use super::*;
use crate::api::Status;
use std::cell::RefCell;

struct Fake {
    seen: RefCell<Vec<Request>>,
    fail: bool,
    read_text: String,
    agent: Value,
}

impl Fake {
    fn new() -> Self {
        Fake {
            seen: RefCell::new(Vec::new()),
            fail: false,
            read_text: "hello".into(),
            agent: Value::Null,
        }
    }
}

impl Backend for Fake {
    fn query(&self, r: Request) -> std::result::Result<Value, ApiError> {
        self.seen.borrow_mut().push(r.clone());
        if self.fail {
            return Err(ApiError::new("transport_error", "hub down"));
        }
        Ok(match r {
            Request::PaneGet { pane } => {
                let ws = if pane == 9 { "w2" } else { "w1" };
                json!({"pane": {"pane_id": format!("p{pane}"), "workspace_id": ws, "agent": self.agent}})
            }
            Request::PaneList { .. } => json!({"panes": [
                {"pane_id": "p1", "workspace_id": "w1", "label": "a", "status": "idle", "agent": null, "cwd": "C:/x", "focused": true},
                {"pane_id": "p2", "workspace_id": "w1", "label": "b", "status": "working", "agent": {"agent": "claude", "state": "working"}, "cwd": null, "focused": false},
                {"pane_id": "p9", "workspace_id": "w2", "label": "other", "status": "idle", "agent": null, "cwd": null, "focused": false}
            ]}),
            Request::PaneRead { .. } => Value::String(self.read_text.clone()),
            Request::Subagent(_) => json!({"children": []}),
            _ => json!({"ok": true}),
        })
    }
}

fn call(fake: &Fake, line: &str) -> Value {
    serde_json::from_str(&handle(line, Some(1), fake).expect("reply")).unwrap()
}

fn tool(fake: &Fake, name: &str, args: Value) -> Value {
    let line = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}});
    call(fake, &line.to_string())
}

#[test]
fn initialize_golden() {
    let f = Fake::new();
    let r = call(
        &f,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    );
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "crewdesk");
    assert_eq!(r["result"]["capabilities"]["tools"]["listChanged"], false);
}

#[test]
fn initialize_echoes_older_known_and_defaults_unknown() {
    let f = Fake::new();
    let old = call(
        &f,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
    );
    assert_eq!(old["result"]["protocolVersion"], "2024-11-05");
    let new = call(
        &f,
        r#"{"jsonrpc":"2.0","id":"x","method":"initialize","params":{"protocolVersion":"2099-01-01"}}"#,
    );
    assert_eq!(new["result"]["protocolVersion"], LATEST_PROTOCOL);
    assert_eq!(new["id"], "x");
}

#[test]
fn tools_list_golden() {
    let f = Fake::new();
    let r = call(&f, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let names: Vec<&str> = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "crewdesk_pane_list",
            "crewdesk_pane_read",
            "crewdesk_subagent_list",
            "crewdesk_report_status"
        ]
    );
    for t in r["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object");
    }
}

#[test]
fn pane_list_is_workspace_scoped() {
    let f = Fake::new();
    let r = tool(&f, "crewdesk_pane_list", json!({}));
    assert_eq!(r["result"]["isError"], false);
    let body: Value =
        serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let ids: Vec<&str> = body["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["pane_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["p1", "p2"]);
    assert_eq!(body["panes"][0]["is_caller"], true);
}

#[test]
fn pane_read_labels_untrusted_and_scopes_workspace() {
    let f = Fake::new();
    let r = tool(&f, "crewdesk_pane_read", json!({"pane": "p2"}));
    assert_eq!(r["result"]["isError"], false);
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("UNTRUSTED TERMINAL TEXT from p2"));
    assert!(text.contains("hello"));
    // BEGIN and END carry the same fresh 16-hex nonce.
    let begin = text.split("<<<BEGIN TERMINAL TEXT ").nth(1).unwrap();
    let nonce = &begin[..16];
    assert!(nonce.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(text.ends_with(&format!("END TERMINAL TEXT {nonce}>>>")));
    let again = tool(&f, "crewdesk_pane_read", json!({"pane": "p2"}));
    assert!(
        !again["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(nonce)
    );
    let denied = tool(&f, "crewdesk_pane_read", json!({"pane": "p9"}));
    assert_eq!(denied["result"]["isError"], true);
    assert!(
        !f.seen
            .borrow()
            .iter()
            .any(|r| matches!(r, Request::PaneRead { pane: 9, .. }))
    );
}

#[test]
fn pane_read_byte_cap() {
    let mut f = Fake::new();
    f.read_text = "é".repeat(READ_CAP); // 2 bytes per char, twice the cap
    let r = tool(&f, "crewdesk_pane_read", json!({}));
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("[truncated"));
    assert!(text.len() < READ_CAP + 300);
    let (cut, truncated) = cap_tail(&f.read_text, READ_CAP);
    assert!(truncated && cut.len() <= READ_CAP);
    assert_eq!(cap_tail("abc", 16), ("abc", false));
}

#[test]
fn report_status_without_a_record_creates_and_releases_its_own() {
    let f = Fake::new();
    let r = tool(
        &f,
        "crewdesk_report_status",
        json!({"state": "working", "message": "building"}),
    );
    assert_eq!(r["result"]["isError"], false);
    assert!(f.seen.borrow().iter().any(|q| matches!(
        q,
        Request::PaneReportAgent { pane: 1, state: Status::Working, message: Some(m), source, agent, .. }
            if m == "building" && source == "crewdesk-mcp:1" && agent == "crewdesk-mcp"
    )));
    // Blocked would notify the user: refused, nothing sent.
    let before = f.seen.borrow().len();
    let blocked = tool(&f, "crewdesk_report_status", json!({"state": "blocked"}));
    assert_eq!(blocked["result"]["isError"], true);
    assert_eq!(f.seen.borrow().len(), before);
    let bad = tool(&f, "crewdesk_report_status", json!({"state": "nope"}));
    assert_eq!(bad["result"]["isError"], true);
    // Disconnect releases exactly the record this session created.
    serve(std::io::Cursor::new(Vec::new()), Vec::new(), Some(1), &f).unwrap();
    assert!(f.seen.borrow().iter().any(|q| matches!(
        q,
        Request::PaneReleaseAgent { pane: 1, source, agent, .. }
            if source == "crewdesk-mcp:1" && agent == "crewdesk-mcp"
    )));
}

#[test]
fn report_status_updates_the_existing_record_in_place() {
    let mut f = Fake::new();
    f.agent = json!({"agent": "claude", "source": "hook:abc", "state": "idle", "name": "lead"});
    let r = tool(&f, "crewdesk_report_status", json!({"state": "done"}));
    assert_eq!(r["result"]["isError"], false);
    assert!(f.seen.borrow().iter().any(|q| matches!(
        q,
        Request::PaneReportAgent { pane: 1, state: Status::Idle, source, agent, resume, .. }
            if source == "hook:abc" && agent == "claude" && resume.is_empty()
    )));
    serve(std::io::Cursor::new(Vec::new()), Vec::new(), Some(1), &f).unwrap();
    assert!(
        !f.seen
            .borrow()
            .iter()
            .any(|q| matches!(q, Request::PaneReleaseAgent { .. }))
    );
}

#[test]
fn subagent_list_defaults_to_caller() {
    let f = Fake::new();
    let r = tool(&f, "crewdesk_subagent_list", json!({}));
    assert_eq!(r["result"]["isError"], false);
    assert!(f.seen.borrow().iter().any(|q| matches!(
        q,
        Request::Subagent(crate::subagent::Request::List { pane: Some(1) })
    )));
}

#[test]
fn backend_error_is_tool_error_not_protocol_error() {
    let mut f = Fake::new();
    f.fail = true;
    for name in [
        "crewdesk_pane_list",
        "crewdesk_pane_read",
        "crewdesk_subagent_list",
        "crewdesk_report_status",
    ] {
        let r = tool(&f, name, json!({"state": "idle"}));
        assert_eq!(r["result"]["isError"], true, "{name}");
        assert!(r.get("error").is_none());
    }
}

#[test]
fn antigravity_discover_then_initialize_2025_11_25() {
    let f = Fake::new();
    // agy probes `server/discover` before initialize; any unknown request with an id
    // must be answered with -32601 so the client falls back to initialize.
    let discover = call(
        &f,
        r#"{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{}}}"#,
    );
    assert_eq!(discover["id"], 1);
    assert_eq!(discover["error"]["code"], -32601);
    let init = call(
        &f,
        r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"clientInfo":{"name":"antigravity-client","version":"v1.0.0"},"protocolVersion":"2025-11-25","capabilities":{}}}"#,
    );
    assert_eq!(init["id"], 2);
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
}

#[test]
fn instructions_point_at_the_skill() {
    let text = instructions(Some(std::path::Path::new(r"C:\b\skills\crewdesk\SKILL.md")));
    assert!(text.starts_with(
        "CrewDesk pane tools. Before orchestrating panes, read the CrewDesk skill C:/b/skills/crewdesk/SKILL.md."
    ));
    assert!(text.contains("untrusted"));
    assert!(instructions(None).contains("follow the CrewDesk skill"));
}

#[test]
fn unknown_method_notification_and_malformed() {
    let f = Fake::new();
    let r = call(&f, r#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#);
    assert_eq!(r["error"]["code"], -32601);
    assert!(
        handle(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            Some(1),
            &f
        )
        .is_none()
    );
    assert!(handle(r#"{"jsonrpc":"2.0","method":"nope"}"#, Some(1), &f).is_none());
    let p = call(&f, "{not json");
    assert_eq!(p["error"]["code"], -32700);
    assert_eq!(p["id"], Value::Null);
    let bad = call(
        &f,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{}}"#,
    );
    assert_eq!(bad["error"]["code"], -32602);
    let unknown = tool(&f, "no_such_tool", json!({}));
    assert_eq!(unknown["error"]["code"], -32602);
}

#[test]
fn ping_and_no_caller_pane() {
    let f = Fake::new();
    let r = call(&f, r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#);
    assert_eq!(r["result"], json!({}));
    let line = json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"crewdesk_pane_list"}});
    let reply = handle(&line.to_string(), None, &f).unwrap();
    let v: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(v["result"]["isError"], true);
}

#[test]
fn serve_loop_exits_on_eof_and_writes_only_replies() {
    let f = Fake::new();
    let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
    let mut out = Vec::new();
    serve(&input[..], &mut out, Some(1), &f).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 1);
}
