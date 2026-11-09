//! Central controller dialog: pick a model, compose a task, select agents, review the plan,
//! start it explicitly, then watch progress and pause or stop. The controller is optional:
//! nothing outside this file waits on it, and every failure leaves terminals and manual
//! dispatch as they were. Disk, model and agent work never run on the window thread.
mod store;
mod view;

use super::chrome::pick;
use super::host::Remote;
use super::model::RenameField;
use crate::automation::orchestrator::{
    Agent, ComposeRequest, execute_plan, inspect_plan_state, propose_plan,
};
use std::path::{Component, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
pub(super) use store::Store;
use store::{Loaded, bounded, describe, load, read_config, save_choice, summary_view};
#[cfg(test)]
use store::{current_plan, status_view};
pub(super) use view::parts;

const MAX_AGENTS: usize = 32;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_MESSAGES: usize = 20;
const MESSAGE_CHARS: usize = 160;
const PROMPT_CHARS: usize = 120;
const ERROR_CHARS: usize = 240;
const MONITOR_PERIOD: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldId {
    #[default]
    Objective,
    Cwd,
    Scopes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Field(FieldId),
    CycleModel,
    CycleEffort,
    ToggleAgent(usize),
    Propose,
    Back,
    Start,
    Pause,
    Stop,
    Resume,
    Refresh,
    NewTask,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Compose,
    Preview,
    Run,
}

/// Where a plan's execution stands, as far as this window knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Running,
    Pausing,
    Stopping,
    Paused,
    Stopped,
    Finished,
    /// Execution returned an error. The durable state says what actually happened.
    Failed,
    /// Found on disk with unfinished work and no live run in this window.
    Recovered,
    /// Tasks are marked running but nothing here is running them: outcome unknown.
    Interrupted,
}

impl Phase {
    fn live(self) -> bool {
        matches!(self, Self::Running | Self::Pausing | Self::Stopping)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusView {
    pub mode: String,
    pub adapter_configured: bool,
    pub model: String,
    pub effort: String,
    pub models: Vec<String>,
    pub efforts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEntry {
    pub id: String,
    pub capabilities: Vec<String>,
    pub command: Vec<String>,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub id: String,
    pub capability: String,
    pub prompt: String,
    pub depends_on: Vec<String>,
    pub eligible: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanPreview {
    pub path: PathBuf,
    pub source: String,
    pub model: Option<String>,
    pub fallback: Option<String>,
    pub tasks: Vec<TaskRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRow {
    pub task: String,
    pub source: String,
    pub target: String,
    pub summary: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SummaryView {
    pub total: usize,
    pub pending: usize,
    pub running: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub blocked: usize,
    pub messages: Vec<MessageRow>,
}

impl SummaryView {
    fn unfinished(&self) -> bool {
        self.pending > 0 || self.running > 0
    }
}

/// Everything the dialog shows. It outlives the dialog, so closing never loses a draft
/// or a running plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    pub status: Option<StatusView>,
    /// Why proposing is unavailable, such as an invalid configuration file.
    pub unavailable: Option<String>,
    pub agents: Vec<AgentEntry>,
    pub agents_note: Option<String>,
    pub objective: RenameField,
    pub cwd: RenameField,
    pub scopes: RenameField,
    pub active: FieldId,
    pub stage: Stage,
    pub phase: Phase,
    pub busy: bool,
    pub message: String,
    pub error: bool,
    pub scroll: f32,
    pub plan: Option<PlanPreview>,
    pub run_path: Option<PathBuf>,
    pub summary: Option<SummaryView>,
    /// The operator left this plan with New task; a refresh must not bring it back.
    pub set_aside: Option<PathBuf>,
}

impl Panel {
    pub(super) fn editing(&self) -> bool {
        self.stage == Stage::Compose && !self.busy
    }

    pub(super) fn field_mut(&mut self) -> &mut RenameField {
        match self.active {
            FieldId::Objective => &mut self.objective,
            FieldId::Cwd => &mut self.cwd,
            FieldId::Scopes => &mut self.scopes,
        }
    }

    pub(super) fn next_field(&mut self) {
        self.active = match self.active {
            FieldId::Objective => FieldId::Cwd,
            FieldId::Cwd => FieldId::Scopes,
            FieldId::Scopes => FieldId::Objective,
        };
    }

    /// Resuming needs a settled state with work left and nothing of unknown outcome.
    pub(super) fn can_resume(&self) -> bool {
        matches!(self.phase, Phase::Paused | Phase::Failed | Phase::Recovered)
            && self.run_path.is_some()
            && self
                .summary
                .as_ref()
                .is_some_and(|s| s.running == 0 && s.pending > 0)
    }

    fn fail(&mut self, message: String) {
        self.busy = false;
        self.error = true;
        self.message = message;
    }

    fn note(&mut self, message: String) {
        self.error = false;
        self.message = message;
    }
}

/// Operator-approved relative write scopes, comma separated.
pub(super) fn parse_scopes(text: &str) -> Result<Vec<PathBuf>, &'static str> {
    let scopes: Vec<PathBuf> = text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(PathBuf::from)
        .collect();
    if scopes.is_empty() {
        return Err("empty");
    }
    let confined = scopes.iter().all(|scope| {
        scope
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    });
    if confined { Ok(scopes) } else { Err("escape") }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ProposeInput {
    objective: String,
    cwd: PathBuf,
    scopes: Vec<PathBuf>,
    agents: Vec<AgentEntry>,
}

/// Checks the draft before anything is sent to a worker.
pub(super) fn prepare_propose(panel: &Panel, zh: bool) -> Result<ProposeInput, String> {
    let composing = [&panel.objective, &panel.cwd, &panel.scopes]
        .iter()
        .any(|field| !field.preedit.is_empty());
    if composing {
        return Err(pick(zh, "Finish composing text first.", "請先完成輸入法組字。").into());
    }
    if panel.unavailable.is_some() {
        return Err(pick(zh, "The controller is unavailable.", "中控目前無法使用。").into());
    }
    let objective = panel.objective.text.trim();
    if objective.is_empty() {
        return Err(pick(zh, "Describe the task first.", "請先輸入任務內容。").into());
    }
    let cwd = PathBuf::from(panel.cwd.text.trim());
    if !cwd.is_absolute() {
        return Err(pick(
            zh,
            "Working folder must be an absolute path.",
            "工作資料夾須為絕對路徑。",
        )
        .into());
    }
    let scopes = parse_scopes(&panel.scopes.text).map_err(|reason| {
        match reason {
            "escape" => pick(
                zh,
                "Write scopes must stay inside the working folder.",
                "寫入範圍必須位於工作資料夾之內。",
            ),
            _ => pick(
                zh,
                "Enter at least one write scope.",
                "請至少輸入一個寫入範圍。",
            ),
        }
        .to_owned()
    })?;
    let agents: Vec<AgentEntry> = panel
        .agents
        .iter()
        .filter(|a| a.selected)
        .cloned()
        .collect();
    if agents.is_empty() {
        return Err(pick(zh, "Select at least one agent.", "請至少選擇一個代理。").into());
    }
    Ok(ProposeInput {
        objective: objective.to_owned(),
        cwd,
        scopes,
        agents,
    })
}

fn propose(store: &Store, input: ProposeInput) -> Result<PlanPreview, String> {
    let config = read_config(store)?;
    std::fs::create_dir_all(&store.dir)
        .map_err(|error| bounded(&error.to_string(), ERROR_CHARS))?;
    let out = store.new_plan();
    let selected: Vec<(String, Vec<String>)> = input
        .agents
        .iter()
        .map(|agent| (agent.id.clone(), agent.capabilities.clone()))
        .collect();
    let request = ComposeRequest {
        objective: input.objective,
        cwd: input.cwd,
        write_scopes: input.scopes,
        agents: input
            .agents
            .into_iter()
            .map(|agent| Agent {
                id: agent.id,
                capabilities: agent.capabilities,
                command: agent.command,
            })
            .collect(),
        max_tasks: None,
        budget_microusd: 0,
        router: None,
    };
    let (receipt, plan) =
        propose_plan(&request, config.as_ref(), &out).map_err(|error| describe(&error))?;
    let tasks = plan
        .tasks
        .iter()
        .map(|task| TaskRow {
            id: bounded(&task.id, 60),
            capability: bounded(&task.capability, 40),
            prompt: bounded(&task.prompt, PROMPT_CHARS),
            depends_on: task.depends_on.clone(),
            eligible: selected
                .iter()
                .filter(|(_, capabilities)| capabilities.contains(&task.capability))
                .map(|(id, _)| id.clone())
                .collect(),
        })
        .collect();
    Ok(PlanPreview {
        path: out,
        source: bounded(&receipt.source, 40),
        model: receipt.controller_model,
        fallback: receipt
            .fallback_reason
            .as_deref()
            .map(|reason| bounded(reason, ERROR_CHARS)),
        tasks,
    })
}

#[derive(Debug, PartialEq)]
pub(super) enum Message {
    Loaded(Box<Loaded>),
    Saved(Result<StatusView, String>),
    Proposed(Result<PlanPreview, String>),
    Progress(SummaryView),
    Finished {
        result: Result<SummaryView, String>,
        durable: Option<SummaryView>,
    },
}

fn settle_after_error(panel: &mut Panel, durable: Option<SummaryView>) {
    if let Some(summary) = durable {
        panel.phase = if summary.running > 0 {
            Phase::Interrupted
        } else {
            Phase::Failed
        };
        panel.summary = Some(summary);
    } else {
        panel.phase = Phase::Failed;
    }
}

fn apply_loaded(panel: &mut Panel, loaded: Loaded) {
    panel.busy = false;
    panel.status = loaded.status;
    panel.unavailable = loaded.unavailable;
    panel.agents_note = loaded.agents_note;
    let previous = std::mem::take(&mut panel.agents);
    panel.agents = loaded
        .agents
        .into_iter()
        .map(|agent| AgentEntry {
            selected: previous
                .iter()
                .any(|old| old.id == agent.id && old.selected),
            ..agent
        })
        .collect();
    if panel.cwd.text.is_empty()
        && let Some(hint) = loaded.cwd_hint
    {
        panel.cwd.caret = hint.chars().count();
        panel.cwd.text = hint;
    }
    if panel.phase.live() || panel.stage == Stage::Preview {
        return;
    }
    let Some((path, summary)) = loaded.current else {
        return;
    };
    if panel.set_aside.as_ref() == Some(&path) {
        return;
    }
    match summary {
        Ok(summary) => {
            if panel.stage == Stage::Compose && !summary.unfinished() {
                return;
            }
            if panel.stage == Stage::Compose
                || matches!(panel.phase, Phase::Recovered | Phase::Interrupted)
            {
                panel.phase = if summary.running > 0 {
                    Phase::Interrupted
                } else {
                    Phase::Recovered
                };
            } else if summary.running > 0 {
                panel.phase = Phase::Interrupted;
            }
            panel.stage = Stage::Run;
            panel.run_path = Some(path);
            panel.summary = Some(summary);
        }
        Err(reason) if panel.stage == Stage::Run => panel.fail(reason),
        Err(_) => {}
    }
}

/// Applies a worker's result. Pure, so each fallback path has a fixture.
pub(super) fn apply(panel: &mut Panel, message: Message, zh: bool) {
    match message {
        Message::Loaded(loaded) => apply_loaded(panel, *loaded),
        Message::Saved(Ok(status)) => {
            panel.busy = false;
            panel.status = Some(status);
        }
        Message::Saved(Err(reason)) => panel.fail(reason),
        Message::Proposed(Ok(plan)) => {
            panel.busy = false;
            panel.message.clear();
            panel.error = false;
            panel.scroll = 0.0;
            panel.plan = Some(plan);
            panel.stage = Stage::Preview;
        }
        // The draft stays in place. No other model or provider is tried.
        Message::Proposed(Err(reason)) => panel.fail(reason),
        Message::Progress(summary) => {
            if panel.phase.live() {
                panel.summary = Some(summary);
            }
        }
        Message::Finished { result, durable } => {
            let requested = panel.phase;
            match result {
                Ok(summary) => {
                    panel.phase = if summary.running > 0 {
                        Phase::Interrupted
                    } else if requested == Phase::Stopping {
                        Phase::Stopped
                    } else if requested == Phase::Pausing && summary.pending > 0 {
                        Phase::Paused
                    } else if summary.pending > 0 {
                        Phase::Recovered
                    } else {
                        Phase::Finished
                    };
                    panel.summary = Some(summary);
                    panel.message.clear();
                    panel.error = false;
                }
                Err(reason) => {
                    settle_after_error(panel, durable);
                    panel.fail(reason);
                    if panel.phase == Phase::Interrupted {
                        panel.message.push_str(pick(
                            zh,
                            " Check the state before doing anything else.",
                            " 請先查核狀態，再做其他操作。",
                        ));
                    }
                }
            }
        }
    }
}

/// Background work for the dialog. It lives in the host, so closing the dialog changes
/// nothing about a run in progress.
pub(super) struct Jobs {
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    cancel: Option<Arc<AtomicBool>>,
    store: Option<Store>,
}

impl Default for Jobs {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            sender,
            receiver,
            cancel: None,
            store: Store::locate().ok(),
        }
    }
}

fn next_in(options: &[String], current: &str) -> Option<String> {
    let position = options.iter().position(|option| option == current);
    options
        .get(position.map_or(0, |index| (index + 1) % options.len()))
        .cloned()
}

impl Jobs {
    #[cfg(test)]
    pub(super) fn with_store(store: Store) -> Self {
        Self {
            store: Some(store),
            ..Self::default()
        }
    }

    fn spawn(&self, name: &str, work: impl FnOnce() + Send + 'static) -> bool {
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(work)
            .is_ok()
    }

    /// Read the configuration, agents and any unfinished plan. Never contacts a model.
    pub(super) fn load(&self, panel: &mut Panel, remote: Remote, zh: bool) {
        let Some(store) = self.store.clone() else {
            panel.unavailable = Some(
                pick(
                    zh,
                    "The CrewDesk home folder is unavailable.",
                    "無法存取 CrewDesk 資料夾。",
                )
                .into(),
            );
            return;
        };
        let sender = self.sender.clone();
        panel.busy = true;
        let started = self.spawn("crewdesk-controller-load", move || {
            let _ = sender.send(Message::Loaded(Box::new(load(&store))));
            remote.wake();
        });
        if !started {
            panel.fail(unavailable_worker(zh));
        }
    }

    fn save(&self, panel: &mut Panel, model: String, effort: String, remote: Remote, zh: bool) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let sender = self.sender.clone();
        panel.busy = true;
        let started = self.spawn("crewdesk-controller-save", move || {
            let _ = sender.send(Message::Saved(save_choice(&store, &model, &effort)));
            remote.wake();
        });
        if !started {
            panel.fail(unavailable_worker(zh));
        }
    }

    fn propose(&self, panel: &mut Panel, remote: Remote, zh: bool) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let input = match prepare_propose(panel, zh) {
            Ok(input) => input,
            Err(reason) => {
                panel.fail(reason);
                return;
            }
        };
        let sender = self.sender.clone();
        panel.busy = true;
        panel.note(pick(zh, "Preparing the plan…", "正在擬定計畫…").into());
        let started = self.spawn("crewdesk-controller-propose", move || {
            let _ = sender.send(Message::Proposed(propose(&store, input)));
            remote.wake();
        });
        if !started {
            panel.fail(unavailable_worker(zh));
        }
    }

    /// Starts or resumes a plan. Only ever called from an explicit operator action.
    fn execute(&mut self, panel: &mut Panel, path: PathBuf, remote: Remote, zh: bool) {
        if self.cancel.is_some() || panel.phase.live() {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        if let Some(name) = path.file_name().and_then(|name| name.to_str())
            && let Err(error) = std::fs::write(store.pointer(), name)
        {
            panel.fail(bounded(&error.to_string(), ERROR_CHARS));
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let monitor_path = path.clone();
        let monitor_done = finished.clone();
        let monitor_sender = self.sender.clone();
        let monitor_remote = remote.clone();
        let monitor = move || {
            while !monitor_done.load(Ordering::Acquire) {
                std::thread::sleep(MONITOR_PERIOD);
                if let Ok(summary) = inspect_plan_state(&monitor_path) {
                    let _ = monitor_sender.send(Message::Progress(summary_view(&summary)));
                    monitor_remote.wake();
                }
            }
        };
        let flag = cancel.clone();
        let sender = self.sender.clone();
        let runner = move || {
            let result = execute_plan(&path, Some(&flag))
                .map(|summary| summary_view(&summary))
                .map_err(|error| describe(&error));
            finished.store(true, Ordering::Release);
            let durable = inspect_plan_state(&path)
                .ok()
                .map(|summary| summary_view(&summary));
            let _ = sender.send(Message::Finished { result, durable });
            remote.wake();
        };
        if !self.spawn("crewdesk-controller-run", runner) {
            panel.fail(unavailable_worker(zh));
            return;
        }
        // Progress is a convenience; the run does not depend on the monitor starting.
        let _ = self.spawn("crewdesk-controller-monitor", monitor);
        self.cancel = Some(cancel);
        panel.run_path = panel
            .run_path
            .clone()
            .or(panel.plan.as_ref().map(|p| p.path.clone()));
        panel.stage = Stage::Run;
        panel.phase = Phase::Running;
        panel.message.clear();
        panel.error = false;
        panel.scroll = 0.0;
    }

    fn request_cancel(&mut self, panel: &mut Panel, phase: Phase) {
        if panel.phase.live()
            && let Some(cancel) = &self.cancel
        {
            cancel.store(true, Ordering::Release);
            panel.phase = phase;
        }
    }

    pub(super) fn run(&mut self, panel: &mut Panel, action: Action, remote: Remote, zh: bool) {
        match action {
            Action::Field(id) if panel.editing() => panel.active = id,
            Action::ToggleAgent(index) if panel.editing() => {
                if let Some(agent) = panel.agents.get_mut(index) {
                    agent.selected = !agent.selected;
                }
            }
            Action::CycleModel | Action::CycleEffort if panel.editing() => {
                let Some(status) = panel.status.clone() else {
                    return;
                };
                let (model, effort) = if action == Action::CycleModel {
                    (next_in(&status.models, &status.model), Some(status.effort))
                } else {
                    (Some(status.model), next_in(&status.efforts, &status.effort))
                };
                if let (Some(model), Some(effort)) = (model, effort) {
                    self.save(panel, model, effort, remote, zh);
                }
            }
            Action::Propose if panel.editing() => self.propose(panel, remote, zh),
            Action::Back if panel.stage == Stage::Preview => {
                panel.stage = Stage::Compose;
                panel.scroll = 0.0;
            }
            Action::Start if panel.stage == Stage::Preview => {
                if let Some(path) = panel.plan.as_ref().map(|plan| plan.path.clone()) {
                    panel.run_path = Some(path.clone());
                    panel.summary = None;
                    self.execute(panel, path, remote, zh);
                }
            }
            Action::Pause => self.request_cancel(panel, Phase::Pausing),
            Action::Stop => self.request_cancel(panel, Phase::Stopping),
            Action::Resume if panel.can_resume() => {
                if let Some(path) = panel.run_path.clone() {
                    self.execute(panel, path, remote, zh);
                }
            }
            Action::Refresh if !panel.phase.live() => self.load(panel, remote, zh),
            Action::NewTask if !panel.phase.live() => {
                panel.set_aside = panel.run_path.take();
                panel.plan = None;
                panel.summary = None;
                panel.phase = Phase::Idle;
                panel.stage = Stage::Compose;
                panel.message.clear();
                panel.error = false;
                panel.scroll = 0.0;
            }
            _ => {}
        }
    }

    /// Applies every finished result, whether or not the dialog is open.
    pub(super) fn poll(&mut self, panel: &mut Panel, zh: bool) -> bool {
        let mut changed = false;
        while let Ok(message) = self.receiver.try_recv() {
            if matches!(message, Message::Finished { .. }) {
                self.cancel = None;
            }
            apply(panel, message, zh);
            changed = true;
        }
        changed
    }
}

fn unavailable_worker(zh: bool) -> String {
    pick(
        zh,
        "Could not start the task. Try again.",
        "無法啟動作業，請重試。",
    )
    .into()
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;
