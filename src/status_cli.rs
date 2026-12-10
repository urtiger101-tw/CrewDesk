//! `crewdesk-hub status`: one call answers "which agents need me". Client-side view over the
//! existing `agent list` API; it never starts a daemon and adds nothing to the wire format.
use crate::api::{Reply, Request, Status};
use crate::cli_error::{usage, usage_bail};
use crate::semantic;
use anyhow::Result;
use serde_json::{Value, json};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const HELP: &str = "crewdesk-hub status [--attention] [--state S]... [--json]  Show which agents need you (blocked, done first)";

const EXAMPLE: &str = "crewdesk-hub status --attention --json";

/// Display order: what needs a human first.
const ORDER: [Status; 5] = [
    Status::Blocked,
    Status::Done,
    Status::Working,
    Status::Idle,
    Status::Unknown,
];

#[derive(Debug, Default, PartialEq)]
struct Opts {
    json: bool,
    attention: bool,
    states: Vec<Status>,
    help: bool,
}

fn parse(args: &[String]) -> Result<Opts> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let state_value = |v: &str| {
            Status::parse(v).ok_or_else(|| {
                usage(format!(
                    "status: unknown state '{v}' (expected idle|working|blocked|done|unknown)\nExample: crewdesk-hub status --state blocked --state done"
                ))
            })
        };
        match arg.as_str() {
            "--json" => o.json = true,
            "--attention" => o.attention = true,
            "-h" | "--help" => o.help = true,
            "--state" => {
                let Some(v) = it.next() else {
                    usage_bail!(
                        "status: --state needs a value (idle|working|blocked|done|unknown)\nExample: crewdesk-hub status --state blocked"
                    );
                };
                o.states.push(state_value(v)?);
            }
            other if other.starts_with("--state=") => {
                o.states.push(state_value(&other["--state=".len()..])?);
            }
            other => {
                usage_bail!("status: unknown argument '{other}'\nUsage: {HELP}\nExample: {EXAMPLE}")
            }
        }
    }
    Ok(o)
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    pane: String,
    place: String,
    who: String,
    status: Status,
    message: String,
    cwd: String,
}

/// Table text from daemon data: line breaks and tabs become spaces and every other control
/// character (ESC included) is dropped, so a label or message cannot move the cursor, recolour
/// the terminal or break the row. `--json` prints the daemon's values unchanged.
fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

fn row_of(v: &Value) -> Option<Row> {
    let s = |x: &Value| clean(x.as_str().unwrap_or(""));
    let agent = &v["agent"];
    let who = [
        &agent["name"],
        &agent["agent"],
        &v["label"],
        &v["detected_agent"],
    ]
    .into_iter()
    .map(s)
    .find(|t| !t.is_empty())
    .unwrap_or_else(|| "-".into());
    let ws = s(&v["workspace_id"]);
    let tab = [&v["window_name"], &v["tab_id"]]
        .into_iter()
        .map(s)
        .find(|t| !t.is_empty())
        .unwrap_or_default();
    Some(Row {
        pane: clean(v["pane_id"].as_str()?),
        place: format!("{ws}/{tab}"),
        who,
        status: Status::parse(v["status"].as_str().unwrap_or("unknown")).unwrap_or(Status::Unknown),
        message: s(&agent["message"]),
        cwd: s(&v["cwd"]),
    })
}

fn rank(status: Status) -> usize {
    ORDER
        .iter()
        .position(|s| *s == status)
        .unwrap_or(ORDER.len())
}

fn pane_num(id: &str) -> usize {
    id.trim_start_matches('p').parse().unwrap_or(usize::MAX)
}

/// Blocked, done, working, idle, unknown; then by pane number. Stable and deterministic.
fn sort_key(r: &Row) -> (usize, usize) {
    (rank(r.status), pane_num(&r.pane))
}

/// Fit `text` into `max` terminal columns (wide CJK characters count as two).
fn truncate(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(3);
    let mut used = 0;
    let mut out: String = text
        .chars()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= keep
        })
        .collect();
    out.push_str("...");
    out
}

fn counts(rows: &[Row]) -> [usize; 5] {
    ORDER.map(|st| rows.iter().filter(|r| r.status == st).count())
}

fn summary(rows: &[Row]) -> String {
    let c = counts(rows);
    let labels = ["need input", "done", "working", "idle", "unknown"];
    let parts: Vec<String> = c
        .iter()
        .zip(labels)
        .filter(|(n, _)| **n > 0)
        .map(|(n, l)| format!("{n} {l}"))
        .collect();
    parts.join(", ")
}

/// Pad to `width` terminal columns, so rows with wide characters still line up.
fn pad(text: &str, width: usize) -> String {
    let n = text.width();
    format!("{text}{}", " ".repeat(width.saturating_sub(n)))
}

/// Plain-text table (no colour) for rows that are already filtered and sorted.
fn render(rows: &[Row], width: usize) -> String {
    if rows.is_empty() {
        return "No agents to show. Start an agent in a pane, or loosen --attention/--state.\n"
            .into();
    }
    let cell = |f: &dyn Fn(&Row) -> String, head: &str| {
        rows.iter()
            .map(|r| f(r).width())
            .chain([head.len()])
            .max()
            .unwrap_or(0)
    };
    let state_of = |r: &Row| {
        let d = semantic::status_descriptor(r.status);
        format!("{} {}", d.ascii_glyph, d.word)
    };
    let w_pane = cell(&|r| r.pane.clone(), "PANE");
    let w_place = cell(&|r| r.place.clone(), "WORKSPACE/TAB");
    let w_who = cell(&|r| truncate(&r.who, 20), "AGENT");
    let w_state = cell(&|r| state_of(r), "STATE");
    let fixed = w_pane + w_place + w_who + w_state + 4 * 2;
    let rest = width.saturating_sub(fixed).max(24);
    let w_msg = (rest / 2).clamp(10, 60);
    let w_cwd = rest.saturating_sub(w_msg + 2).max(8);
    let line = |a: &str, b: &str, c: &str, d: &str, e: &str, f: &str| {
        format!(
            "{}  {}  {}  {}  {}  {}",
            pad(a, w_pane),
            pad(b, w_place),
            pad(c, w_who),
            pad(d, w_state),
            pad(e, w_msg),
            f
        )
        .trim_end()
        .to_string()
    };
    let mut out = line("PANE", "WORKSPACE/TAB", "AGENT", "STATE", "MESSAGE", "CWD");
    out.push('\n');
    for r in rows {
        out.push_str(&line(
            &r.pane,
            &r.place,
            &truncate(&r.who, 20),
            &state_of(r),
            &truncate(&r.message, w_msg),
            &truncate(&r.cwd, w_cwd),
        ));
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&summary(rows));
    out.push('\n');
    out
}

fn counts_json(rows: &[Row]) -> Value {
    let c = counts(rows);
    let mut m = serde_json::Map::new();
    for (st, n) in ORDER.iter().zip(c) {
        m.insert(st.as_str().into(), json!(n));
    }
    Value::Object(m)
}

fn terminal_width() -> usize {
    crossterm::terminal::size()
        .map(|(c, _)| c as usize)
        .ok()
        .or_else(|| std::env::var("COLUMNS").ok()?.parse().ok())
        .unwrap_or(120)
}

/// Returns the process exit code: 0 ok, 1 runtime (no daemon), usage errors via `Err` (exit 2).
pub fn run(args: &[String]) -> Result<i32> {
    let opts = parse(args)?;
    if opts.help {
        println!(
            "{HELP}\n\n  --attention   only agents that need you (blocked, done)\n  --state S     only this state; repeatable (idle|working|blocked|done|unknown)\n  --json        {{\"result\":{{\"agents\":[...],\"counts\":{{...}}}}}} on stdout\n\nExample: {EXAMPLE}"
        );
        return Ok(0);
    }
    let value = match crate::client::request(Request::AgentList) {
        Ok(Reply::Json(v)) => v,
        Ok(Reply::Text(_)) => json!({"agents": []}),
        Err(e) => {
            eprintln!("{}", json!({"error": e}));
            return Ok(1);
        }
    };
    let mut items: Vec<(Row, Value)> = value["agents"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| Some((row_of(v)?, v.clone())))
                .collect()
        })
        .unwrap_or_default();
    items.retain(|(r, _)| {
        (!opts.attention || matches!(r.status, Status::Blocked | Status::Done))
            && (opts.states.is_empty() || opts.states.contains(&r.status))
    });
    items.sort_by_key(|(r, _)| sort_key(r));
    let rows: Vec<Row> = items.iter().map(|(r, _)| r.clone()).collect();
    if opts.json {
        let agents: Vec<&Value> = items.iter().map(|(_, v)| v).collect();
        println!(
            "{}",
            json!({"result": {"agents": agents, "counts": counts_json(&rows)}})
        );
    } else {
        print!("{}", render(&rows, terminal_width()));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Daemon-provided table fields are single-line, and fit terminal columns (33c7104).
        #[test]
        fn prop_status_table_fields_are_control_free_and_column_bounded(
            text in "[a-z界字\u{0000}-\u{001f}\u{007f}-\u{009f}]{1,48}",
            width in 3usize..40,
        ) {
            let raw = serde_json::json!({
                "pane_id": "p1",
                "agent": {"name": text, "message": text},
                "workspace_id": text,
                "window_name": text,
                "cwd": text,
            });
            let row = row_of(&raw).unwrap();
            for field in [&row.who, &row.place, &row.message, &row.cwd] {
                prop_assert!(field.chars().all(|c| !c.is_control()));
                let cell = pad(&truncate(field, width), width);
                prop_assert_eq!(cell.width(), width);
            }
        }
    }

    fn row(pane: &str, status: Status, msg: &str) -> Row {
        Row {
            pane: pane.into(),
            place: "w1/main".into(),
            who: "claude".into(),
            status,
            message: msg.into(),
            cwd: "C:/work".into(),
        }
    }

    #[test]
    fn sorts_blocked_done_working_idle_unknown() {
        let mut rows = [
            row("p1", Status::Idle, ""),
            row("p10", Status::Working, ""),
            row("p2", Status::Unknown, ""),
            row("p3", Status::Blocked, ""),
            row("p9", Status::Done, ""),
            row("p4", Status::Blocked, ""),
        ];
        rows.sort_by_key(sort_key);
        let ids: Vec<_> = rows.iter().map(|r| r.pane.as_str()).collect();
        assert_eq!(ids, ["p3", "p4", "p9", "p10", "p1", "p2"]);
    }

    #[test]
    fn render_table_and_summary() {
        let rows = vec![
            row("p1", Status::Blocked, "needs approval"),
            row("p2", Status::Blocked, "x"),
            row("p3", Status::Done, ""),
            row("p4", Status::Working, ""),
        ];
        let out = render(&rows, 100);
        assert!(out.starts_with("PANE"), "{out}");
        assert!(out.contains("needs approval"));
        assert!(out.contains("needs input"));
        assert!(
            out.trim_end().ends_with("2 need input, 1 done, 1 working"),
            "{out}"
        );
        assert!(!out.contains('\u{1b}'));
    }

    #[test]
    fn render_truncates_to_width_and_handles_empty() {
        let long = "m".repeat(300);
        let out = render(&[row("p1", Status::Working, &long)], 80);
        assert!(out.contains("..."));
        assert!(out.lines().all(|l| l.chars().count() < 200));
        assert!(render(&[], 80).starts_with("No agents"));
    }

    #[test]
    fn control_characters_never_reach_the_table() {
        let v = json!({
            "pane_id": "p1\u{1b}[2J",
            "workspace_id": "w1\u{7}",
            "window_name": "main\u{1b}]0;title\u{7}",
            "label": "lab\u{0}el",
            "cwd": "C:/x\u{1b}[31m\ty",
            "status": "blocked",
            "agent": {"name": "cl\u{9b}aude", "message": "line1\r\nline2\u{1b}[0m\u{8}"},
        });
        let row = row_of(&v).unwrap();
        assert_eq!(row.pane, "p1[2J");
        assert_eq!(row.place, "w1/main]0;title");
        assert_eq!(row.who, "claude");
        assert_eq!(row.message, "line1  line2[0m");
        assert_eq!(row.cwd, "C:/x[31m y");
        let out = render(&[row], 120);
        assert!(!out.chars().any(|c| c.is_control() && c != '\n'), "{out:?}");
        assert_eq!(out.lines().count(), 4, "{out}");
        // --json prints the daemon's value, so the raw text is still there for agents.
        assert_eq!(v["agent"]["message"], "line1\r\nline2\u{1b}[0m\u{8}");
    }

    #[test]
    fn wide_characters_are_padded_and_truncated_by_display_width() {
        assert_eq!(pad("代理", 6), "代理  ");
        assert_eq!(pad("ab", 4), "ab  ");
        assert_eq!(truncate("工作階段名稱", 8), "工作...");
        assert_eq!(truncate("工作", 4), "工作");
        let mut cjk = row("p1", Status::Blocked, "需要核准");
        cjk.place = "w1/主分頁".into();
        cjk.who = "克勞德".into();
        let rows = [cjk, row("p2", Status::Done, "ok")];
        let out = render(&rows, 120);
        let lines: Vec<&str> = out.lines().collect();
        // The columns after a wide cell start at the same terminal column on every line.
        let col = |line: &str, needle: &str| line[..line.find(needle).unwrap()].width();
        assert_eq!(col(lines[0], "AGENT"), col(lines[1], "克勞德"), "{out}");
        assert_eq!(col(lines[0], "AGENT"), col(lines[2], "claude"), "{out}");
        let blocked = semantic::status_descriptor(Status::Blocked);
        let blocked = format!("{} {}", blocked.ascii_glyph, blocked.word);
        assert_eq!(col(lines[0], "STATE"), col(lines[1], &blocked), "{out}");
        assert_eq!(col(lines[0], "MESSAGE"), col(lines[1], "需要核准"), "{out}");
        assert_eq!(col(lines[0], "MESSAGE"), col(lines[2], "ok"), "{out}");
    }

    #[test]
    fn parses_flags_and_rejects_bad_ones() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = parse(&a(&[
            "--json",
            "--attention",
            "--state",
            "idle",
            "--state=done",
        ]))
        .unwrap();
        assert!(o.json && o.attention);
        assert_eq!(o.states, [Status::Idle, Status::Done]);
        for bad in [&["--bogus"][..], &["--state"], &["--state", "sleepy"]] {
            let e = parse(&a(bad)).unwrap_err();
            assert_eq!(crate::cli_error::exit_code(&e), 2);
            assert!(e.to_string().contains("Example") || e.to_string().contains("expected"));
        }
    }
}
