use super::super::canvas::UiAction;
use super::super::dialogs::DialogPart;
use super::*;
use crate::automation::decision::Mode;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::time::Instant;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "crew-controller-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn store(&self) -> Store {
        Store::new(self.0.join("controller"))
    }

    fn write(&self, name: &str, text: &str) {
        let dir = self.0.join("controller");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn field(text: &str) -> RenameField {
    RenameField {
        text: text.into(),
        ..Default::default()
    }
}

fn absolute() -> String {
    if cfg!(windows) {
        r"C:\work".to_owned()
    } else {
        "/work".to_owned()
    }
}

fn agent(id: &str, selected: bool) -> AgentEntry {
    AgentEntry {
        id: id.into(),
        capabilities: vec!["code".into()],
        command: vec!["tool".into()],
        selected,
    }
}

fn ready() -> Panel {
    Panel {
        status: Some(status_view(None)),
        objective: field("Refactor the parser"),
        cwd: field(&absolute()),
        scopes: field("src, tests"),
        agents: vec![agent("a", true), agent("b", false)],
        ..Default::default()
    }
}

fn labels(parts: &[DialogPart]) -> Vec<String> {
    parts
        .iter()
        .flat_map(|part| match part {
            DialogPart::Buttons(buttons) => {
                buttons.iter().map(|b| format!("{:?}", b.action)).collect()
            }
            DialogPart::Device(_, button) => vec![format!("{:?}", button.action)],
            _ => Vec::new(),
        })
        .collect()
}

fn offers(parts: &[DialogPart], action: Action) -> bool {
    labels(parts).contains(&format!("{:?}", UiAction::Controller(action)))
}

fn texts(parts: &[DialogPart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            DialogPart::Line(text, _) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn summary(pending: usize, running: usize, succeeded: usize) -> SummaryView {
    SummaryView {
        total: pending + running + succeeded,
        pending,
        running,
        succeeded,
        ..Default::default()
    }
}

fn loaded_with(current: Option<(PathBuf, Result<SummaryView, String>)>) -> Loaded {
    Loaded {
        status: Some(status_view(None)),
        unavailable: None,
        agents: Vec::new(),
        agents_note: None,
        cwd_hint: None,
        current,
    }
}

fn running_panel() -> Panel {
    Panel {
        stage: Stage::Run,
        phase: Phase::Running,
        run_path: Some(PathBuf::from("plan.json")),
        ..Default::default()
    }
}

#[test]
fn scopes_are_relative_and_confined() {
    assert_eq!(
        parse_scopes(" src , tests/a ,, ").unwrap(),
        [PathBuf::from("src"), PathBuf::from("tests/a")]
    );
    assert_eq!(parse_scopes(" , "), Err("empty"));
    assert_eq!(parse_scopes("../secrets"), Err("escape"));
    assert_eq!(parse_scopes("src/../../x"), Err("escape"));
    let rooted = if cfg!(windows) { r"C:\x" } else { "/x" };
    assert_eq!(parse_scopes(rooted), Err("escape"));
}

#[test]
fn a_proposal_needs_every_operator_choice() {
    assert_eq!(prepare_propose(&ready(), false).unwrap().agents.len(), 1);
    let cases: [fn(&mut Panel); 6] = [
        |p| p.objective = field("  "),
        |p| p.cwd = field("relative/path"),
        |p| p.scopes = field(""),
        |p| p.scopes = field("../up"),
        |p| p.agents[0].selected = false,
        |p| p.objective.preedit = "ni".into(),
    ];
    for change in cases {
        let mut panel = ready();
        change(&mut panel);
        assert!(prepare_propose(&panel, false).is_err());
    }
    let mut unavailable = ready();
    unavailable.unavailable = Some("bad".into());
    assert!(prepare_propose(&unavailable, false).is_err());
}

#[test]
fn no_configuration_means_offline_local_rules() {
    let temp = Temp::new();
    let loaded = load(&temp.store());
    assert_eq!(loaded.status.as_ref().unwrap().mode, "local");
    assert_eq!(loaded.unavailable, None);
    assert_eq!(loaded.agents_note.as_deref(), Some(""));
    let mut panel = Panel::default();
    apply(&mut panel, Message::Loaded(Box::new(loaded)), false);
    let parts = parts(false, &panel);
    assert!(texts(&parts).contains("local rules, offline"));
    assert!(texts(&parts).contains("No agents defined"));
    assert!(texts(&parts).contains("keep working without this panel"));
}

#[test]
fn an_invalid_configuration_is_shown_and_never_replaced() {
    let temp = Temp::new();
    temp.write("config.json", "{not json");
    let loaded = load(&temp.store());
    assert_eq!(loaded.status, None);
    let mut panel = ready();
    apply(&mut panel, Message::Loaded(Box::new(loaded)), false);
    let shown = parts(false, &panel);
    assert!(texts(&shown).contains("Controller unavailable"));
    assert!(!offers(&shown, Action::Propose));
    assert_eq!(
        panel.objective.text, "Refactor the parser",
        "the draft is kept"
    );
}

#[test]
fn malformed_or_duplicate_agents_are_reported() {
    for text in [
        "not json",
        r#"[{"id":"a","capabilities":[],"command":[]}]"#,
        r#"[{"id":"a","capabilities":[],"command":["x"]},{"id":"a","capabilities":[],"command":["y"]}]"#,
    ] {
        let temp = Temp::new();
        temp.write("agents.json", text);
        let loaded = load(&temp.store());
        assert!(loaded.agents.is_empty(), "{text}");
        assert!(!loaded.agents_note.unwrap().is_empty(), "{text}");
    }
}

#[test]
fn a_reload_keeps_which_agents_were_selected() {
    let mut panel = ready();
    let mut loaded = loaded_with(None);
    loaded.agents = vec![agent("a", false), agent("b", false), agent("c", false)];
    apply(&mut panel, Message::Loaded(Box::new(loaded)), false);
    let selected: Vec<bool> = panel.agents.iter().map(|a| a.selected).collect();
    assert_eq!(selected, [true, false, false]);
}

#[test]
fn saving_a_choice_changes_only_model_and_effort() {
    let temp = Temp::new();
    temp.write(
        "config.json",
        r#"{"mode":"auto","command":["node","adapter.mjs"],"timeout_ms":9000}"#,
    );
    let store = temp.store();
    let status = save_choice(&store, "gpt-6.1-sol", "xhigh").unwrap();
    assert_eq!(
        (status.model.as_str(), status.effort.as_str()),
        ("gpt-6.1-sol", "xhigh")
    );
    let config = read_config(&store).unwrap().unwrap();
    assert_eq!(config.mode, Mode::Auto);
    assert_eq!(config.command, ["node", "adapter.mjs"]);
    assert_eq!(config.timeout_ms, 9000);
    assert!(save_choice(&store, "not-a-model", "high").is_err());
    assert_eq!(
        read_config(&store).unwrap().unwrap().controller_model,
        "gpt-6.1-sol"
    );
}

#[test]
fn cycling_wraps_and_tolerates_an_unknown_current_value() {
    let options = ["a".to_owned(), "b".to_owned()];
    assert_eq!(next_in(&options, "a").as_deref(), Some("b"));
    assert_eq!(next_in(&options, "b").as_deref(), Some("a"));
    assert_eq!(next_in(&options, "gone").as_deref(), Some("a"));
    assert_eq!(next_in(&[], "a"), None);
}

#[test]
fn proposal_failures_keep_the_draft_and_offer_a_retry() {
    for reason in [
        "adapter not found",
        "adapter timed out after 60000 ms",
        "adapter returned malformed JSON",
    ] {
        let mut panel = ready();
        panel.busy = true;
        apply(&mut panel, Message::Proposed(Err(reason.into())), false);
        assert_eq!(panel.stage, Stage::Compose);
        assert_eq!(panel.objective.text, "Refactor the parser");
        let shown = parts(false, &panel);
        assert!(texts(&shown).contains(reason));
        assert!(offers(&shown, Action::Propose));
    }
}

#[test]
fn a_local_fallback_never_looks_like_the_controller_ran() {
    let mut panel = ready();
    apply(
        &mut panel,
        Message::Proposed(Ok(PlanPreview {
            path: PathBuf::from("p.json"),
            source: "rules".into(),
            model: Some("gpt-6-luna".into()),
            fallback: Some("adapter timed out".into()),
            tasks: vec![TaskRow {
                id: "t1".into(),
                capability: "code".into(),
                prompt: "Do it".into(),
                depends_on: vec![],
                eligible: vec!["a".into()],
            }],
        })),
        false,
    );
    let shown = parts(false, &panel);
    let text = texts(&shown);
    assert!(text.contains("using local rules"));
    assert!(text.contains("adapter timed out"));
    assert!(text.contains("Planned by: rules"));
    assert!(
        !text.contains("gpt-6-luna"),
        "the model did not produce this plan"
    );
    assert!(text.contains("t1 · code → a"));
    assert!(offers(&shown, Action::Start));
}

#[test]
fn a_plan_without_tasks_cannot_be_started() {
    let mut panel = ready();
    panel.stage = Stage::Preview;
    panel.plan = Some(PlanPreview::default());
    assert!(!offers(&parts(false, &panel), Action::Start));
}

#[test]
fn run_controls_match_the_phase() {
    let mut panel = running_panel();
    panel.summary = Some(summary(1, 1, 0));
    let shown = parts(false, &panel);
    assert!(offers(&shown, Action::Pause));
    assert!(offers(&shown, Action::Stop));
    assert!(!offers(&shown, Action::Resume));
    assert!(!offers(&shown, Action::NewTask));

    panel.phase = Phase::Paused;
    panel.summary = Some(summary(1, 0, 1));
    let shown = parts(false, &panel);
    assert!(offers(&shown, Action::Resume));
    assert!(!offers(&shown, Action::Pause));
}

#[test]
fn pause_ends_as_paused_and_stop_as_stopped() {
    for (requested, expected) in [
        (Phase::Pausing, Phase::Paused),
        (Phase::Stopping, Phase::Stopped),
    ] {
        let mut panel = running_panel();
        panel.phase = requested;
        apply(
            &mut panel,
            Message::Finished {
                result: Ok(summary(2, 0, 1)),
                durable: None,
            },
            false,
        );
        assert_eq!(panel.phase, expected);
    }
}

#[test]
fn a_mid_run_error_with_unknown_tasks_offers_inspection_not_retry() {
    let mut panel = running_panel();
    apply(
        &mut panel,
        Message::Finished {
            result: Err("worker pipe broke".into()),
            durable: Some(summary(1, 1, 1)),
        },
        false,
    );
    assert_eq!(panel.phase, Phase::Interrupted);
    let shown = parts(false, &panel);
    assert!(!offers(&shown, Action::Resume));
    assert!(offers(&shown, Action::Refresh));
    assert!(texts(&shown).contains("worker pipe broke"));
    assert!(texts(&shown).contains("unknown outcome"));
}

#[test]
fn a_mid_run_error_with_settled_tasks_can_resume_explicitly() {
    let mut panel = running_panel();
    apply(
        &mut panel,
        Message::Finished {
            result: Err("budget".into()),
            durable: Some(summary(2, 0, 1)),
        },
        false,
    );
    assert_eq!(panel.phase, Phase::Failed);
    assert!(offers(&parts(false, &panel), Action::Resume));
}

#[test]
fn late_progress_cannot_overwrite_a_finished_run() {
    let mut panel = running_panel();
    apply(
        &mut panel,
        Message::Finished {
            result: Ok(summary(0, 0, 3)),
            durable: None,
        },
        false,
    );
    apply(&mut panel, Message::Progress(summary(1, 2, 0)), false);
    assert_eq!(panel.phase, Phase::Finished);
    assert_eq!(panel.summary, Some(summary(0, 0, 3)));
}

#[test]
fn opening_finds_unfinished_work_and_waits_for_the_operator() {
    let mut panel = Panel::default();
    let path = PathBuf::from("plan.json");
    apply(
        &mut panel,
        Message::Loaded(Box::new(loaded_with(Some((
            path.clone(),
            Ok(summary(2, 0, 1)),
        ))))),
        false,
    );
    assert_eq!(panel.stage, Stage::Run);
    assert_eq!(panel.phase, Phase::Recovered);
    assert_eq!(panel.run_path, Some(path));
    assert!(offers(&parts(false, &panel), Action::Resume));
}

#[test]
fn opening_never_offers_to_rerun_tasks_of_unknown_outcome() {
    let mut panel = Panel::default();
    apply(
        &mut panel,
        Message::Loaded(Box::new(loaded_with(Some((
            PathBuf::from("plan.json"),
            Ok(summary(1, 1, 0)),
        ))))),
        false,
    );
    assert_eq!(panel.phase, Phase::Interrupted);
    assert!(!offers(&parts(false, &panel), Action::Resume));
}

#[test]
fn a_finished_or_set_aside_plan_does_not_reopen() {
    let path = PathBuf::from("plan.json");
    let mut done = Panel::default();
    apply(
        &mut done,
        Message::Loaded(Box::new(loaded_with(Some((
            path.clone(),
            Ok(summary(0, 0, 3)),
        ))))),
        false,
    );
    assert_eq!(done.stage, Stage::Compose);

    let mut aside = Panel {
        set_aside: Some(path.clone()),
        ..Default::default()
    };
    apply(
        &mut aside,
        Message::Loaded(Box::new(loaded_with(Some((path, Ok(summary(2, 0, 0))))))),
        false,
    );
    assert_eq!(aside.stage, Stage::Compose);
}

#[test]
fn reloading_during_a_live_run_leaves_it_alone() {
    let mut panel = running_panel();
    panel.summary = Some(summary(1, 1, 0));
    apply(
        &mut panel,
        Message::Loaded(Box::new(loaded_with(Some((
            PathBuf::from("other.json"),
            Ok(summary(9, 0, 0)),
        ))))),
        false,
    );
    assert_eq!(panel.phase, Phase::Running);
    assert_eq!(panel.run_path, Some(PathBuf::from("plan.json")));
}

#[test]
fn pointer_files_cannot_escape_the_store() {
    let temp = Temp::new();
    let store = temp.store();
    temp.write("outside.json", "{}");
    for name in ["../outside.json", r"..\outside.json", "a/b.json", ""] {
        temp.write("current-plan.txt", name);
        assert_eq!(current_plan(&store), None, "{name}");
    }
    temp.write("plan-1.json", "{}");
    temp.write("current-plan.txt", "plan-1.json\n");
    assert_eq!(
        current_plan(&store),
        Some(temp.0.join("controller/plan-1.json"))
    );
}

#[cfg(windows)]
fn synthetic_agent(marker: &Path) -> Vec<String> {
    let path = marker.display();
    let json = r#"{"usage":{"input_tokens":1,"output_tokens":1},"summary":"done"}"#;
    vec![
        "powershell.exe".into(),
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-Command".into(),
        format!("Add-Content -LiteralPath '{path}' 'ran'; [Console]::Out.Write('{json}')"),
    ]
}

#[cfg(unix)]
fn synthetic_agent(marker: &Path) -> Vec<String> {
    let path = marker.display();
    let json = r#"{"usage":{"input_tokens":1,"output_tokens":1},"summary":"done"}"#;
    vec![
        "sh".into(),
        "-c".into(),
        format!("echo ran >> '{path}'; printf '%s' '{json}'"),
    ]
}

fn pump_until(jobs: &mut Jobs, panel: &mut Panel, what: &str, done: impl Fn(&Panel) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(panel) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {panel:?}"
        );
        jobs.poll(panel, false);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn compose_review_start_and_finish_with_local_rules_and_a_synthetic_agent() {
    let temp = Temp::new();
    std::fs::create_dir_all(temp.0.join("work")).unwrap();
    let marker = temp.0.join("runs.txt");
    let agents = serde_json::json!([
        {"id": "dev", "capabilities": ["code"], "command": synthetic_agent(&marker)},
    ]);
    temp.write("agents.json", &agents.to_string());
    let mut jobs = Jobs::with_store(temp.store());
    let remote = Remote::default();
    let mut panel = Panel::default();

    jobs.load(&mut panel, remote.clone(), false);
    pump_until(&mut jobs, &mut panel, "load", |p| !p.busy);
    assert_eq!(panel.agents.len(), 1, "{:?}", panel.agents_note);
    panel.objective = field("Rename a helper");
    panel.cwd = field(&temp.0.join("work").display().to_string());
    panel.scopes = field("src");
    jobs.run(&mut panel, Action::ToggleAgent(0), remote.clone(), false);

    jobs.run(&mut panel, Action::Propose, remote.clone(), false);
    pump_until(&mut jobs, &mut panel, "preview", |p| !p.busy);
    assert_eq!(panel.stage, Stage::Preview, "{}", panel.message);
    assert!(!marker.exists(), "proposing must not run any agent");
    let plan = panel.plan.clone().unwrap();
    assert_eq!(plan.fallback, None);
    assert!(!plan.tasks.is_empty());

    jobs.run(&mut panel, Action::Start, remote.clone(), false);
    pump_until(&mut jobs, &mut panel, "finish", |p| !p.phase.live());
    assert_eq!(panel.phase, Phase::Finished, "{}", panel.message);
    let finished = panel.summary.clone().unwrap();
    assert_eq!(finished.succeeded, plan.tasks.len());

    let runs = std::fs::read_to_string(&marker).unwrap().lines().count();
    assert_eq!(runs, plan.tasks.len());
    jobs.run(&mut panel, Action::Resume, remote, false);
    std::thread::sleep(Duration::from_millis(100));
    jobs.poll(&mut panel, false);
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap().lines().count(),
        runs,
        "completed work is not replayed"
    );
}
