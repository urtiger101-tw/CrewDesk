//! Bounded server event journal. Waiting never holds the multiplexer lock.
use crate::api::{ApiError, ApiResult, Reply, Request as ApiRequest, lock};
use crate::server::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CAPACITY: usize = 512;
const OUTPUT: &str = "pane.output";
const MAX_WAIT_MS: u64 = 600_000;
/// Bounds of one read's filter, checked by the CLI (usage error) and the daemon.
const MAX_KINDS: usize = 32;
const MAX_KIND_BYTES: usize = 64;
const USAGE: &str = "usage: crewdesk-hub events list|wait [--after N] [--epoch E] [--limit N] [--kind K]... [--pane pN] [--timeout MS]\nexample: crewdesk-hub events wait --kind agent.status --pane p1 --timeout 30000";

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub cursor: u64,
    pub timestamp_ms: u64,
    pub kind: String,
    pub pane_id: Option<String>,
    pub data: Value,
}

pub struct Journal {
    epoch: String,
    cursor: u64,
    entries: VecDeque<Event>,
    /// Cursor of each pane's single retained `pane.output` entry.
    output_cursor: HashMap<usize, u64>,
    /// Highest cursor dropped because the ring was full. A reader at `after` lost events only
    /// when this is above `after`; entries superseded by coalescing never count as lost.
    evicted_through: u64,
}

impl Default for Journal {
    fn default() -> Self {
        let epoch = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        Self {
            epoch,
            cursor: 0,
            entries: VecDeque::new(),
            output_cursor: HashMap::new(),
            evicted_through: 0,
        }
    }
}

impl Journal {
    pub(crate) fn epoch(&self) -> &str {
        &self.epoch
    }

    /// Append an event. `pane.output` is a "this pane printed something" hint recorded on every
    /// PTY read, so each pane keeps only its newest one: the previous entry is dropped (the cursor
    /// still advances) and busy panes cannot push lifecycle events out of the ring.
    pub fn record(&mut self, kind: &str, pane: Option<usize>, data: Value) {
        self.cursor = self.cursor.saturating_add(1);
        // The insert runs for every output record; only a superseded entry is removed.
        if kind == OUTPUT
            && let Some(id) = pane
            && let Some(old) = self.output_cursor.insert(id, self.cursor)
            && let Ok(index) = self.entries.binary_search_by_key(&old, |e| e.cursor)
        {
            self.entries.remove(index);
        }
        if self.entries.len() == CAPACITY
            && let Some(evicted) = self.entries.pop_front()
        {
            self.evicted_through = evicted.cursor;
            if evicted.kind == OUTPUT
                && let Some(id) = evicted
                    .pane_id
                    .as_deref()
                    .and_then(crate::api::parse_pane_id)
                && self.output_cursor.get(&id) == Some(&evicted.cursor)
            {
                self.output_cursor.remove(&id);
            }
        }
        self.entries.push_back(Event {
            cursor: self.cursor,
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64,
            kind: kind.to_string(),
            pane_id: pane.map(crate::api::pane_id_str),
            data,
        });
    }

    fn read(
        &self,
        after: u64,
        limit: usize,
        epoch: Option<&str>,
        filter: &Filter,
    ) -> Result<Value, ApiError> {
        if epoch.is_some_and(|e| e != self.epoch) {
            return Err(ApiError::new(
                "server_restarted",
                "event epoch changed; get a fresh snapshot and start at cursor 0",
            ));
        }
        if after > self.cursor {
            return Err(ApiError::new(
                "invalid_cursor",
                "cursor is ahead of this server; start at cursor 0",
            ));
        }
        let lost = after < self.evicted_through;
        let start = self.entries.partition_point(|e| e.cursor <= after);
        let entries: Vec<&Event> = self
            .entries
            .range(start..)
            .filter(|e| filter.matches(e))
            .take(limit)
            .collect();
        // A filtered read that returned less than a page scanned everything: resume after the
        // newest cursor so the next wait does not rescan entries that can never match.
        let next = match entries.last() {
            Some(last) if filter.is_empty() || entries.len() == limit => last.cursor,
            _ if filter.is_empty() => after,
            _ => self.cursor,
        };
        Ok(json!({
            "epoch": self.epoch,
            "events": entries,
            "cursor": next,
            "latest_cursor": self.cursor,
            "events_lost": lost,
            "filter_applied": true,
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Read {
        after: u64,
        limit: usize,
        epoch: Option<String>,
        timeout_ms: u64,
        /// Event kinds to return: an exact kind, or a prefix ending in '.' ("agent."). Empty: all.
        #[serde(default)]
        kinds: Vec<String>,
        /// Only events about this pane (events without a pane never match). None: all.
        #[serde(default)]
        pane: Option<usize>,
    },
}

/// The event filter of one read. Prepared once per request, applied under the state lock.
struct Filter {
    kinds: Vec<String>,
    pane: Option<String>,
}

impl Filter {
    fn new(kinds: Vec<String>, pane: Option<usize>) -> Self {
        Self {
            kinds,
            pane: pane.map(crate::api::pane_id_str),
        }
    }

    fn is_empty(&self) -> bool {
        self.kinds.is_empty() && self.pane.is_none()
    }

    fn matches(&self, event: &Event) -> bool {
        self.pane
            .as_ref()
            .is_none_or(|pane| event.pane_id.as_ref() == Some(pane))
            && (self.kinds.is_empty() || self.kinds.iter().any(|k| kind_matches(k, &event.kind)))
    }
}

fn kind_matches(pattern: &str, kind: &str) -> bool {
    if pattern.ends_with('.') {
        kind.starts_with(pattern)
    } else {
        kind == pattern
    }
}

/// Why a filter list is out of bounds, or None when it is acceptable.
fn kinds_error(kinds: &[String]) -> Option<String> {
    if kinds.len() > MAX_KINDS {
        return Some(format!(
            "at most {MAX_KINDS} event kinds per read (got {}); use a prefix such as agent. to cover a family",
            kinds.len()
        ));
    }
    kinds.iter().find(|k| k.len() > MAX_KIND_BYTES).map(|k| {
        format!(
            "event kinds are at most {MAX_KIND_BYTES} bytes (got {})",
            k.len()
        )
    })
}

/// Whether `req` is an events read with a kind or pane filter.
pub fn requests_filter(req: &ApiRequest) -> bool {
    matches!(req, ApiRequest::Events(Request::Read { kinds, pane, .. }) if !kinds.is_empty() || pane.is_some())
}

/// Client side of a filtered read: a daemon that predates event filters ignores `kinds` and
/// `pane` and replies with every event, without `"filter_applied": true`. Turn that reply
/// into an error instead of handing unfiltered events to a caller that asked for a filter.
pub fn check_filter_applied(filtered: bool, reply: ApiResult) -> ApiResult {
    match reply {
        Ok(Reply::Json(v)) if filtered && v["filter_applied"] != true => Err(ApiError::new(
            "unsupported_by_daemon",
            "the running hub predates event filters (--kind/--pane) and returned unfiltered events; \
             restart the hub with the new build, or drop --kind/--pane and filter client-side, \
             e.g. crewdesk-hub events wait --timeout 30000",
        )),
        Ok(Reply::Text(_)) if filtered => Err(ApiError::new(
            "unsupported_by_daemon",
            "the running hub replied to a filtered events read without JSON; restart the hub with the new build",
        )),
        other => other,
    }
}

fn usage(message: impl std::fmt::Display) -> String {
    format!("{message}\n{USAGE}")
}

pub fn parse(sub: &str, args: &[String]) -> Result<ApiRequest, String> {
    if !matches!(sub, "list" | "wait") {
        return Err(usage(format!(
            "unknown events command '{sub}'; expected list or wait"
        )));
    }
    let mut after = 0;
    let mut limit = 100;
    let mut timeout_ms = if sub == "wait" { 30_000 } else { 0 };
    let mut epoch = None;
    let mut kinds = Vec::new();
    let mut pane = None;
    let mut seen = std::collections::HashSet::new();
    let mut i = 0;
    while i < args.len() {
        if crate::api::cli::is_help_flag(&args[i]) {
            return Err(crate::api::cli::HELP.into());
        }
        let (key, inline) = args[i]
            .split_once('=')
            .map_or((args[i].as_str(), None), |(k, v)| (k, Some(v)));
        if !matches!(
            key,
            "--after" | "--limit" | "--epoch" | "--timeout" | "--kind" | "--pane"
        ) {
            return Err(usage(format!("unknown option: {key}")));
        }
        if key != "--kind" && !seen.insert(key) {
            return Err(usage(format!("duplicate option: {key}")));
        }
        i += 1;
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args
                    .get(i)
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| usage(format!("missing value for {key}")))?;
                i += 1;
                v
            }
        };
        let number = || {
            value
                .parse::<u64>()
                .map_err(|_| usage(format!("{key} must be a nonnegative integer")))
        };
        match key {
            "--after" => after = number()?,
            "--limit" => {
                let n = number()?;
                if !(1..=CAPACITY as u64).contains(&n) {
                    return Err(usage(format!("--limit must be 1..{CAPACITY}")));
                }
                limit = n as usize;
            }
            "--epoch" => epoch = Some(value.to_string()),
            "--kind" => {
                if value.trim().is_empty() || value.trim() != value {
                    return Err(usage(format!(
                        "--kind needs an event kind such as agent.status, or a prefix ending in '.' such as agent. (got {value:?})"
                    )));
                }
                if !kinds.iter().any(|k| k == value) {
                    kinds.push(value.to_string());
                }
                if let Some(error) = kinds_error(&kinds) {
                    return Err(usage(format!("--kind: {error}")));
                }
            }
            "--pane" => pane = Some(crate::api::parse_pane_id(value).ok_or_else(|| {
                usage(format!(
                    "invalid pane id '{value}' for --pane (expected p<N> or %<N>, e.g. --pane p1)"
                ))
            })?),
            "--timeout" if sub == "wait" => timeout_ms = number()?,
            _ => return Err(usage("--timeout requires events wait")),
        }
    }
    if timeout_ms > MAX_WAIT_MS {
        return Err(usage(format!("--timeout must not exceed {MAX_WAIT_MS} ms")));
    }
    Ok(ApiRequest::Events(Request::Read {
        after,
        limit,
        epoch,
        timeout_ms,
        kinds,
        pane,
    }))
}

pub fn handle(shared: &Shared, req: Request) -> ApiResult {
    let Request::Read {
        after,
        limit,
        epoch,
        timeout_ms,
        kinds,
        pane,
    } = req;
    if !(1..=CAPACITY).contains(&limit) || timeout_ms > MAX_WAIT_MS {
        return Err(ApiError::invalid(
            "limit must be 1..512 and timeout <= 600000 ms",
        ));
    }
    if kinds.iter().any(|k| k.trim().is_empty()) {
        return Err(ApiError::invalid(
            "event kinds must be nonempty, e.g. agent.status or agent.",
        ));
    }
    if let Some(error) = kinds_error(&kinds) {
        return Err(ApiError::invalid(error));
    }
    let filter = Filter::new(kinds, pane);
    let end = Instant::now() + Duration::from_millis(timeout_ms);
    let (mut after, mut lost) = (after, false);
    loop {
        let mut result = {
            lock(shared)
                .events
                .read(after, limit, epoch.as_deref(), &filter)?
        };
        lost |= result["events_lost"] == true;
        if result["events"].as_array().is_some_and(|v| !v.is_empty()) || Instant::now() >= end {
            result["events_lost"] = lost.into();
            return Ok(Reply::Json(result));
        }
        // Nothing matched: later polls need not rescan what this one already skipped.
        if !filter.is_empty() {
            after = result["cursor"].as_u64().unwrap_or(after);
        }
        std::thread::sleep(
            Duration::from_millis(25).min(end.saturating_duration_since(Instant::now())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// An adjacent option cannot supply a missing event option value (8a9b731).
        #[test]
        fn prop_events_reject_an_option_in_place_of_a_value(
            key in prop::sample::select(vec!["--kind", "--epoch", "--after", "--limit", "--timeout", "--pane"]),
            other in "--[a-z]{1,16}",
            sub in prop::sample::select(vec!["list", "wait"]),
        ) {
            let args = [key.to_owned(), other];
            let message = parse(sub, &args).unwrap_err();
            let expected = format!("missing value for {key}");
            prop_assert!(message.starts_with(&expected), "{message}");
        }

        /// Both the wire and CLI filters cap kind count and UTF-8 byte length (33c7104).
        #[test]
        fn prop_events_limit_filter_count_and_bytes(
            count in 28usize..38,
            size in 18usize..25,
            wide in any::<bool>(),
        ) {
            let atom = if wide { "界" } else { "a" };
            let kinds: Vec<_> = (0..count).map(|i| format!("{i}.{}", atom.repeat(size))).collect();
            let args: Vec<_> = kinds.iter().map(|kind| format!("--kind={kind}")).collect();
            let fits = count <= 32 && kinds.iter().all(|kind| kind.len() <= 64);
            prop_assert_eq!(kinds_error(&kinds).is_none(), fits);
            prop_assert_eq!(parse("list", &args).is_ok(), fits);
        }

        /// Filtered readers require a daemon acknowledgement regardless of the event payload (33c7104).
        #[test]
        fn prop_events_require_ack_for_filtered_replies(
            cursor in any::<u64>(),
            filtered in any::<bool>(),
            flag in prop::option::of(any::<bool>()),
        ) {
            let mut reply = serde_json::json!({ "cursor": cursor, "events": [] });
            if let Some(flag) = flag {
                reply["filter_applied"] = flag.into();
            }
            match check_filter_applied(filtered, Ok(Reply::Json(reply.clone()))) {
                Err(error) => {
                    prop_assert!(filtered && flag != Some(true));
                    prop_assert_eq!(error.code, "unsupported_by_daemon");
                }
                Ok(Reply::Json(result)) => {
                    prop_assert!(!filtered || flag == Some(true));
                    prop_assert_eq!(result, reply);
                }
                Ok(other) => prop_assert!(false, "unexpected reply: {other:?}"),
            }
        }
    }

    fn all() -> Filter {
        Filter::new(Vec::new(), None)
    }

    fn kinds(list: &[&str], pane: Option<usize>) -> Filter {
        Filter::new(list.iter().map(|k| k.to_string()).collect(), pane)
    }

    fn cursors(value: &Value) -> Vec<u64> {
        value["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["cursor"].as_u64().unwrap())
            .collect()
    }

    #[test]
    fn bounded_history_reports_loss_and_supports_pagination() {
        let mut j = Journal::default();
        for i in 0..600 {
            j.record("pane.created", Some(i), json!({}));
        }
        let r = j.read(0, 2, None, &all()).unwrap();
        assert_eq!(r["events_lost"], true);
        assert_eq!(r["events"].as_array().unwrap().len(), 2);
        assert_eq!(r["cursor"], 90);
        assert_eq!(r["filter_applied"], true);
        assert_eq!(
            j.read(90, 1, None, &all()).unwrap()["events"][0]["cursor"],
            91
        );
        assert_eq!(j.read(88, 1, None, &all()).unwrap()["events_lost"], false);
        assert_eq!(j.read(87, 1, None, &all()).unwrap()["events_lost"], true);
        assert_eq!(j.entries.len(), CAPACITY);
    }

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Output bursts retain the newest event per pane and keep lifecycle
        /// events without reporting cursor loss (f0e8583).
        #[test]
        fn prop_events_coalesce_latest_output_without_losing_lifecycle(
            panes in prop::collection::vec(1usize..=8, 2..28),
            extra in 1usize..14,
        ) {
            let mut journal = Journal::default();
            journal.record("agent.status", Some(1), json!({"state": "working"}));
            let mut newest = std::collections::BTreeMap::new();
            for (i, &pane) in panes.iter().cycle().take(CAPACITY + extra).enumerate() {
                journal.record("pane.output", Some(pane), json!({"index": i}));
                newest.insert(format!("p{pane}"), i);
            }
            let reply = journal.read(0, CAPACITY, None, &all()).unwrap();
            prop_assert_eq!(&reply["events_lost"], &Value::Bool(false));
            let events = reply["events"].as_array().unwrap();
            prop_assert_eq!(&events[0]["kind"], "agent.status");
            prop_assert_eq!(events.len(), newest.len() + 1);
            for event in &events[1..] {
                let pane = event["pane_id"].as_str().unwrap();
                prop_assert_eq!(event["data"]["index"].as_u64().unwrap(), newest.remove(pane).unwrap() as u64);
            }
            prop_assert!(newest.is_empty());
        }
    }

    #[test]
    fn output_is_coalesced_per_pane_and_never_evicts_lifecycle_events() {
        let mut j = Journal::default();
        j.record("pane.output", Some(1), json!({"bytes": 1}));
        j.record("agent.status", Some(1), json!({"state": "working"}));
        for i in 0..10_000 {
            j.record("pane.output", Some(i % 3 + 1), json!({"bytes": i}));
        }
        assert_eq!(j.entries.len(), 4, "one status + one output per pane");
        assert_eq!(j.output_cursor.len(), 3);
        let r = j.read(0, 512, None, &all()).unwrap();
        assert_eq!(r["events_lost"], false, "coalescing gaps are not losses");
        assert_eq!(r["latest_cursor"], 10_002);
        assert_eq!(r["events"][0]["kind"], "agent.status");
        assert_eq!(cursors(&r), [2, 10_000, 10_001, 10_002]);
        // The newest output of each pane carries its latest data.
        assert_eq!(r["events"][3]["data"]["bytes"], 9_999);
        // A reader past a coalesced cursor still sees the pane's newer output once.
        assert_eq!(
            cursors(&j.read(5_000, 10, None, &all()).unwrap()),
            [10_000, 10_001, 10_002]
        );
    }

    #[test]
    fn loss_counts_only_capacity_evictions_of_unseen_entries() {
        let mut j = Journal::default();
        for i in 0..CAPACITY + 10 {
            j.record("task.created", None, json!({"i": i}));
            j.record("pane.output", Some(1), json!({}));
        }
        // Cursor 2k+1 are tasks; the ring holds the newest 511 tasks + 1 output.
        assert_eq!(j.entries.len(), CAPACITY);
        let oldest = j.entries.front().unwrap().cursor;
        assert_eq!(
            j.read(oldest - 1, 1, None, &all()).unwrap()["events_lost"],
            false
        );
        assert_eq!(
            j.read(oldest - 3, 1, None, &all()).unwrap()["events_lost"],
            true
        );
        // An evicted output entry also leaves the per-pane index.
        let mut j = Journal::default();
        j.record("pane.output", Some(7), json!({}));
        for _ in 0..CAPACITY {
            j.record("pane.created", Some(1), json!({}));
        }
        assert!(!j.output_cursor.contains_key(&7));
        assert_eq!(j.read(0, 1, None, &all()).unwrap()["events_lost"], true);
    }

    #[test]
    fn filters_match_exact_kinds_prefixes_and_panes() {
        let mut j = Journal::default();
        j.record("agent.status", Some(1), json!({})); // 1
        j.record("agent.status", Some(2), json!({})); // 2
        j.record("agent.released", Some(1), json!({})); // 3
        j.record("agentx.other", Some(1), json!({})); // 4
        j.record("task.created", None, json!({})); // 5
        j.record("pane.output", Some(1), json!({})); // 6
        let read = |f: &Filter| cursors(&j.read(0, 100, None, f).unwrap());
        assert_eq!(read(&kinds(&["agent.status"], None)), [1, 2]);
        assert_eq!(read(&kinds(&["agent."], None)), [1, 2, 3]);
        assert_eq!(read(&kinds(&["agent"], None)), Vec::<u64>::new());
        assert_eq!(read(&kinds(&["agent.status", "task."], None)), [1, 2, 5]);
        assert_eq!(read(&kinds(&[], Some(1))), [1, 3, 4, 6]);
        assert_eq!(read(&kinds(&["agent.status"], Some(1))), [1]);
    }

    #[test]
    fn filtered_reads_advance_past_skipped_entries() {
        let mut j = Journal::default();
        j.record("pane.output", Some(1), json!({}));
        j.record("pane.output", Some(2), json!({}));
        let f = kinds(&["agent.status"], Some(1));
        let r = j.read(0, 10, None, &f).unwrap();
        assert_eq!(cursors(&r), Vec::<u64>::new());
        assert_eq!(r["cursor"], 2, "nothing can match up to the newest cursor");
        // Unfiltered empty reads keep the caller's cursor, as before.
        assert_eq!(j.read(2, 10, None, &all()).unwrap()["cursor"], 2);
        j.record("agent.status", Some(1), json!({}));
        j.record("agent.status", Some(1), json!({}));
        let page = j.read(2, 1, None, &f).unwrap();
        assert_eq!(
            (cursors(&page), page["cursor"].clone()),
            (vec![3], json!(3))
        );
    }

    #[test]
    fn restart_and_future_cursor_are_explicit_errors() {
        let j = Journal::default();
        assert_eq!(
            j.read(0, 1, Some("old"), &all()).unwrap_err().code,
            "server_restarted"
        );
        assert_eq!(
            j.read(1, 1, None, &all()).unwrap_err().code,
            "invalid_cursor"
        );
    }

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parser_rejects_bad_limits_and_unknown_options() {
        assert!(parse("wait", &args("--after=1 --timeout 5")).is_ok());
        for bad in [
            "--limit 0",
            "--limit 513",
            "--timeout 600001",
            "--after 0 --after 1",
            "--pane 0 --pane 1",
            "--bad x",
            "--kind=",
            "--kind",
            "--pane x1",
            "--pane",
        ] {
            let error = parse("wait", &args(bad)).unwrap_err();
            assert!(
                error.contains("example: crewdesk-hub events"),
                "{bad}: {error}"
            );
            assert!(!error.contains("crew events"), "{error}");
        }
        assert!(parse("list", &[String::new()]).is_err());
        assert!(parse("list", &["--kind".into(), " agent.".into()]).is_err());
        assert!(
            parse("tail", &[])
                .unwrap_err()
                .starts_with("unknown events command 'tail'")
        );
    }

    #[test]
    fn kind_lists_are_bounded_on_the_cli_and_the_daemon() {
        let many: Vec<String> = (0..=MAX_KINDS)
            .flat_map(|i| ["--kind".to_string(), format!("k{i}.")])
            .collect();
        let error = parse("list", &many).unwrap_err();
        assert!(error.contains("at most 32 event kinds"), "{error}");
        assert!(error.contains("example: crewdesk-hub events"), "{error}");
        assert!(parse("list", &many[..2 * MAX_KINDS]).is_ok());
        let long = format!("--kind={}", "a".repeat(MAX_KIND_BYTES + 1));
        let error = parse("wait", &[long]).unwrap_err();
        assert!(error.contains("at most 64 bytes"), "{error}");
        assert!(parse("wait", &[format!("--kind={}", "a".repeat(MAX_KIND_BYTES))]).is_ok());

        let shared: Shared =
            std::sync::Arc::new(std::sync::Mutex::new(crate::server::test_state()));
        let read = |kinds: Vec<String>| {
            handle(
                &shared,
                Request::Read {
                    after: 0,
                    limit: 1,
                    epoch: None,
                    timeout_ms: 0,
                    kinds,
                    pane: None,
                },
            )
        };
        let too_many = (0..=MAX_KINDS).map(|i| format!("k{i}.")).collect();
        assert_eq!(read(too_many).unwrap_err().code, "invalid_argument");
        let too_long = vec!["a".repeat(MAX_KIND_BYTES + 1)];
        assert_eq!(read(too_long).unwrap_err().code, "invalid_argument");
        assert!(read(vec!["a".repeat(MAX_KIND_BYTES)]).is_ok());
    }

    #[test]
    fn filtered_reads_require_the_daemon_to_confirm_the_filter() {
        let filtered = |args_: &str| requests_filter(&parse("list", &args(args_)).unwrap());
        assert!(filtered("--kind agent."));
        assert!(filtered("--pane p1"));
        assert!(!filtered("--after 3"));
        let old = || Ok(Reply::Json(json!({"events": [], "cursor": 0})));
        let new = || Ok(Reply::Json(json!({"events": [], "filter_applied": true})));
        let error = check_filter_applied(true, old()).unwrap_err();
        assert_eq!(error.code, "unsupported_by_daemon");
        assert!(
            error.message.contains("predates event filters"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("crewdesk-hub events"),
            "{}",
            error.message
        );
        assert!(check_filter_applied(true, new()).is_ok());
        assert!(check_filter_applied(false, old()).is_ok());
        let wrong = Ok(Reply::Json(json!({"events": [], "filter_applied": "yes"})));
        assert!(check_filter_applied(true, wrong).is_err());
        assert!(check_filter_applied(true, Ok(Reply::Text(String::new()))).is_err());
        // Daemon errors pass through unchanged.
        let refused = check_filter_applied(true, Err(ApiError::invalid("bad")));
        assert_eq!(refused.unwrap_err().code, "invalid_argument");
    }

    #[test]
    fn parser_accepts_repeated_kinds_and_pane_forms() {
        let parsed = parse(
            "wait",
            &args("--kind agent.status --kind=task. --kind agent.status --pane %3"),
        )
        .unwrap();
        let ApiRequest::Events(Request::Read { kinds, pane, .. }) = parsed else {
            panic!("{parsed:?}");
        };
        assert_eq!(kinds, ["agent.status", "task."]);
        assert_eq!(pane, Some(3));
        assert!(matches!(
            parse("list", &args("--pane p12")),
            Ok(ApiRequest::Events(Request::Read { pane: Some(12), .. }))
        ));
    }

    #[test]
    fn old_clients_requests_deserialize_without_filters() {
        let old = json!({"Read": {"after": 1, "limit": 5, "epoch": null, "timeout_ms": 0}});
        let request: Request = serde_json::from_value(old).unwrap();
        assert_eq!(
            request,
            Request::Read {
                after: 1,
                limit: 5,
                epoch: None,
                timeout_ms: 0,
                kinds: Vec::new(),
                pane: None,
            }
        );
    }

    #[test]
    fn parser_rejects_an_option_used_as_a_missing_value() {
        assert!(
            parse("wait", &args("--epoch --timeout"))
                .unwrap_err()
                .starts_with("missing value for --epoch\n")
        );
        assert!(
            parse("wait", &args("--after --limit 5"))
                .unwrap_err()
                .starts_with("missing value for --after\n")
        );
        assert!(parse("wait", &args("--epoch=--example")).is_ok());
    }
}
