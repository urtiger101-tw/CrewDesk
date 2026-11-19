use super::{process, router};
use anyhow::{Context, Result, bail, ensure};
use router::{RouteDecision, RouteRequest, RouterConfig, Usage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

mod planner;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub state_file: PathBuf,
    pub max_parallel: usize,
    pub budget_microusd: u64,
    pub router: RouterConfig,
    pub agents: Vec<Agent>,
    pub tasks: Vec<Task>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub id: String,
    pub capabilities: Vec<String>,
    /// Exact argv placeholders: {model}, {effort}, {prompt}, {task_id}.
    pub command: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub capability: String,
    pub prompt: String,
    pub cwd: PathBuf,
    pub write_scopes: Vec<PathBuf>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub priority: i32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub timeout_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Running,
    Succeeded,
    Failed,
    Blocked,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TaskState {
    pub status: Status,
    pub agent: Option<String>,
    pub route: Option<RouteDecision>,
    pub reserved_microusd: u64,
    pub charged_microusd: u64,
    pub usage: Option<Usage>,
    pub note: String,
}

impl Default for TaskState {
    fn default() -> Self {
        Self {
            status: Status::Pending,
            agent: None,
            route: None,
            reserved_microusd: 0,
            charged_microusd: 0,
            usage: None,
            note: String::new(),
        }
    }
}

/// Structured inspectable message passed between dependent tasks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskMessage {
    pub task_id: String,
    pub source_agent: String,
    pub target_agent: String,
    pub summary: String,
    pub timestamp_secs: u64,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct State {
    pub plan_sha256: String,
    pub tasks: BTreeMap<String, TaskState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<TaskMessage>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskOutput {
    usage: Usage,
    summary: String,
}

struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn save(path: &Path, state: &State) -> Result<()> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(state)?;
    let temp = PathBuf::from(format!(
        "{}.{}-{}.pending",
        path.display(),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    let result = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&temp, path)
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.context("replace automation state")
}

fn load(path: &Path) -> Result<(Plan, State, PathBuf)> {
    let path = std::fs::canonicalize(path).context("open automation plan")?;
    let bytes = std::fs::read(&path)?;
    let mut plan: Plan = serde_json::from_slice(&bytes).context("invalid orchestrator plan")?;
    let base = path.parent().context("plan directory")?;
    if !plan.state_file.is_absolute() {
        plan.state_file = base.join(&plan.state_file);
    }
    plan.state_file = if plan.state_file.exists() {
        std::fs::canonicalize(&plan.state_file)?
    } else {
        let parent = std::fs::canonicalize(plan.state_file.parent().context("state_file parent")?)
            .context("state_file parent must exist")?;
        parent.join(
            plan.state_file
                .file_name()
                .context("state_file needs a filename")?,
        )
    };
    ensure!(
        plan.state_file != path,
        "state_file must differ from the plan"
    );
    for task in &mut plan.tasks {
        task.cwd = std::fs::canonicalize(base.join(&task.cwd))
            .with_context(|| format!("task {} cwd", task.id))?;
        ensure!(task.cwd.is_dir(), "task {} cwd is not a directory", task.id);
    }
    validate(&plan)?;
    // Preserve exact-config identity and the directories those bytes resolve to.
    let hash = format!(
        "{:x}",
        Sha256::new()
            .chain_update(&bytes)
            .chain_update(serde_json::to_vec(&plan)?)
            .finalize()
    );
    let state = load_state(&plan, &hash)?;
    let state_path = plan.state_file.clone();
    Ok((plan, state, state_path))
}

fn load_state(plan: &Plan, hash: &str) -> Result<State> {
    Ok(if plan.state_file.exists() {
        let state: State = serde_json::from_slice(&std::fs::read(&plan.state_file)?)
            .context("invalid orchestrator state; inspect instead of rerunning tasks")?;
        ensure!(
            state.plan_sha256 == hash,
            "plan changed; use a new state_file or restore the original plan"
        );
        ensure!(
            state.tasks.keys().eq(plan
                .tasks
                .iter()
                .map(|t| &t.id)
                .collect::<BTreeSet<_>>()
                .into_iter()),
            "state task IDs differ from plan"
        );
        state
    } else {
        State {
            plan_sha256: hash.into(),
            tasks: plan
                .tasks
                .iter()
                .map(|t| (t.id.clone(), TaskState::default()))
                .collect(),
            messages: Vec::new(),
        }
    })
}

fn validate(plan: &Plan) -> Result<()> {
    ensure!(
        plan.max_parallel > 0 && plan.max_parallel <= 64,
        "max_parallel must be 1..64"
    );
    ensure!(!plan.tasks.is_empty(), "plan requires tasks");
    router::validate(&plan.router)?;
    let mut agents = BTreeSet::new();
    for agent in &plan.agents {
        ensure!(
            !agent.id.trim().is_empty() && agents.insert(&agent.id),
            "agent IDs must be unique and nonempty"
        );
        ensure!(
            agent.command.first().is_some_and(|s| !s.trim().is_empty()),
            "agent {} command is empty",
            agent.id
        );
    }
    let mut ids = BTreeSet::new();
    for task in &plan.tasks {
        ensure!(
            !task.id.trim().is_empty() && ids.insert(&task.id),
            "task IDs must be unique and nonempty"
        );
        ensure!(
            task.timeout_ms > 0,
            "task {} timeout must be positive",
            task.id
        );
        ensure!(
            !task.prompt.trim().is_empty(),
            "task {} prompt is empty",
            task.id
        );
        ensure!(
            plan.agents
                .iter()
                .any(|a| a.capabilities.contains(&task.capability)),
            "task {} has no capable agent",
            task.id
        );
        ensure!(
            !task.write_scopes.is_empty(),
            "task {} requires write_scopes (use . for its whole cwd)",
            task.id
        );
        for scope in &task.write_scopes {
            ensure!(
                !scope.as_os_str().is_empty()
                    && !scope.is_absolute()
                    && scope
                        .components()
                        .all(|p| matches!(p, Component::Normal(_) | Component::CurDir)),
                "task {} scope must be a relative path without ..",
                task.id
            );
        }
    }
    let mut visited = BTreeSet::new();
    while visited.len() < ids.len() {
        let before = visited.len();
        for task in &plan.tasks {
            for dependency in &task.depends_on {
                ensure!(ids.contains(dependency), "unknown dependency {dependency}");
            }
            if task.depends_on.iter().all(|id| visited.contains(id)) {
                visited.insert(&task.id);
            }
        }
        ensure!(visited.len() > before, "task dependencies contain a cycle");
    }
    Ok(())
}

fn scope_paths(task: &Task) -> Vec<PathBuf> {
    task.write_scopes
        .iter()
        .map(|scope| {
            let mut path = task.cwd.clone();
            for component in scope.components() {
                if let Component::Normal(part) = component {
                    path.push(part);
                }
            }
            #[cfg(windows)]
            {
                PathBuf::from(path.to_string_lossy().to_lowercase())
            }
            #[cfg(not(windows))]
            {
                path
            }
        })
        .collect()
}

fn conflicts(a: &Task, b: &Task) -> bool {
    scope_paths(a).iter().any(|a| {
        scope_paths(b)
            .iter()
            .any(|b| a.starts_with(b) || b.starts_with(a))
    })
}

fn total(state: &State) -> Result<u64> {
    state.tasks.values().try_fold(0_u64, |sum, task| {
        sum.checked_add(task.charged_microusd)
            .and_then(|s| s.checked_add(task.reserved_microusd))
            .context("cost ledger overflow")
    })
}

pub fn execute(plan: &Plan, state: &mut State, state_path: &Path) -> Result<()> {
    execute_with_cancel(plan, state, state_path, None)
}

pub fn execute_with_cancel(
    plan: &Plan,
    state: &mut State,
    state_path: &Path,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<()> {
    ensure!(
        !state.tasks.values().any(|s| s.status == Status::Running),
        "interrupted running tasks found; inspect work and reconcile the state before resuming (no automatic replay)"
    );
    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|threads| -> Result<()> {
        let mut active = BTreeSet::<String>::new();
        loop {
            let is_cancelled = cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
            if !is_cancelled {
                let mut candidates: Vec<_> = plan
                    .tasks
                    .iter()
                    .filter(|t| state.tasks[&t.id].status == Status::Pending)
                    .collect();
                candidates.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));
                for task in candidates {
                    if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                        break;
                    }
                    if active.len() >= plan.max_parallel {
                        break;
                    }
                    if task.depends_on.iter().any(|id| {
                        matches!(state.tasks[id].status, Status::Failed | Status::Blocked)
                    }) {
                        let entry = state.tasks.get_mut(&task.id).unwrap();
                        entry.status = Status::Blocked;
                        entry.note = "dependency failed or blocked".into();
                        save(state_path, state)?;
                        continue;
                    }
                    if !task
                        .depends_on
                        .iter()
                        .all(|id| state.tasks[id].status == Status::Succeeded)
                    {
                        continue;
                    }
                    if plan
                        .tasks
                        .iter()
                        .any(|other| active.contains(&other.id) && conflicts(task, other))
                    {
                        continue;
                    }
                    let agent = plan.agents.iter().find(|agent| {
                        agent.capabilities.contains(&task.capability)
                            && !active
                                .iter()
                                .any(|id| state.tasks[id].agent.as_ref() == Some(&agent.id))
                    });
                    let Some(agent) = agent else {
                        continue;
                    };
                    if state.tasks[&task.id].route.is_none() {
                        let request = RouteRequest {
                            task_id: task.id.clone(),
                            capability: task.capability.clone(),
                            input_tokens: task.input_tokens,
                            output_tokens: task.output_tokens,
                        };
                        match router::route_task(&plan.router, &request, &task.prompt, &task.cwd) {
                            Ok(decision) => {
                                state.tasks.get_mut(&task.id).unwrap().route = Some(decision)
                            }
                            Err(error) => {
                                let entry = state.tasks.get_mut(&task.id).unwrap();
                                entry.status = Status::Failed;
                                entry.note = format!("router failed: {error:#}");
                                save(state_path, state)?;
                                continue;
                            }
                        }
                    }
                    let decision = state.tasks[&task.id].route.as_ref().unwrap().clone();
                    if total(state)?
                        .checked_add(decision.estimated_microusd)
                        .is_none_or(|n| n > plan.budget_microusd)
                    {
                        continue;
                    }
                    let entry = state.tasks.get_mut(&task.id).unwrap();
                    entry.status = Status::Running;
                    entry.agent = Some(agent.id.clone());
                    entry.reserved_microusd = decision.estimated_microusd;
                    entry.note = "usage pending; reservation is not measured spending".into();
                    active.insert(task.id.clone());
                    let argv: Vec<_> = agent
                        .command
                        .iter()
                        .map(|arg| match arg.as_str() {
                            "{model}" => decision.model.clone(),
                            "{effort}" => {
                                decision.effort.clone().unwrap_or_else(|| "medium".into())
                            }
                            "{prompt}" => task.prompt.clone(),
                            "{task_id}" => task.id.clone(),
                            _ => arg.clone(),
                        })
                        .collect();
                    let mut input =
                        serde_json::json!({"task":task,"model":decision.model,"agent":agent.id});
                    if let Some(effort) = &decision.effort {
                        input["effort"] = serde_json::json!(effort);
                    }
                    let mut dependencies = Vec::new();
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    for dep_id in &task.depends_on {
                        if let Some(dep_state) = state.tasks.get(dep_id) {
                            dependencies.push(serde_json::json!({
                                "taskId": dep_id,
                                "sourceAgent": dep_state.agent.clone().unwrap_or_default(),
                                "targetAgent": agent.id.clone(),
                                "status": dep_state.status,
                                "summary": dep_state.note.clone(),
                                "usage": dep_state.usage,
                            }));
                            if dep_state.status == Status::Succeeded {
                                state.messages.push(TaskMessage {
                                    task_id: dep_id.clone(),
                                    source_agent: dep_state.agent.clone().unwrap_or_default(),
                                    target_agent: agent.id.clone(),
                                    summary: dep_state.note.clone(),
                                    timestamp_secs: now,
                                });
                            }
                        }
                    }
                    if !dependencies.is_empty() {
                        input["dependencies"] = serde_json::json!(dependencies);
                    }
                    save(state_path, state)?; // Durable reservation and messages precede the executable.
                    let input = serde_json::to_vec(&input)?;
                    let sender = sender.clone();
                    threads.spawn(move || {
                        let result = process::run(&argv, &task.cwd, Some(&input), task.timeout_ms);
                        let _ = sender.send((task.id.clone(), result));
                    });
                }
            }
            if active.is_empty() {
                let cancelled =
                    cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
                if !cancelled {
                    for entry in state
                        .tasks
                        .values_mut()
                        .filter(|s| s.status == Status::Pending)
                    {
                        entry.status = Status::Blocked;
                        entry.note = "budget exhausted or dependency blocked".into();
                    }
                }
                save(state_path, state)?;
                break;
            }
            let (id, result) = receiver.recv().context("task executor disconnected")?;
            active.remove(&id);
            let entry = state.tasks.get_mut(&id).unwrap();
            let parsed = result.and_then(|output| {
                ensure!(
                    output.status.success(),
                    "executor exit {:?}: {}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stderr)
                );
                serde_json::from_slice::<TaskOutput>(&output.stdout).context(
                    "executor must return JSON {usage:{input_tokens,output_tokens},summary}",
                )
            });
            match parsed {
                Ok(output) => {
                    let model = plan
                        .router
                        .models
                        .iter()
                        .find(|m| m.id == entry.route.as_ref().unwrap().model)
                        .unwrap();
                    match router::cost(model, &output.usage) {
                        Ok(cost) => {
                            entry.charged_microusd = cost;
                            entry.usage = Some(output.usage);
                            entry.status = Status::Succeeded;
                            entry.note = output.summary.clone();
                        }
                        Err(error) => {
                            entry.charged_microusd = entry.reserved_microusd;
                            entry.status = Status::Failed;
                            entry.note = format!(
                                "unaccountable usage; retained estimate, inspect provider usage: {error:#}"
                            );
                        }
                    }
                }
                Err(error) => {
                    entry.charged_microusd = entry.reserved_microusd;
                    entry.status = Status::Failed;
                    entry.note = format!("usage unknown; retained estimate: {error:#}");
                }
            }
            entry.reserved_microusd = 0;
            save(state_path, state)?;
        }
        Ok(())
    })
}

/// `orchestrator propose REQUEST [--config CONTROLLER] --out PLAN`.
/// Produces one validated plan file and never executes a task or agent.
fn propose(args: &[String]) -> Result<()> {
    let mut request = None;
    let mut config = None;
    let mut out = None;
    let mut execute_flags = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        if !name.starts_with("--") {
            crate::cli_error::usage_ensure!(request.is_none(), "propose accepts one request file");
            request = Some(PathBuf::from(arg));
            continue;
        }
        if name == "--execute" {
            // Recorded and then refused, so the message explains why nothing ran.
            execute_flags.push(name.to_owned());
            continue;
        }
        let value = inline
            .or_else(|| args.next().map(String::as_str))
            .ok_or_else(|| crate::cli_error::usage(format!("{name} requires a value")))?;
        match name {
            "--out" => {
                crate::cli_error::usage_ensure!(out.is_none(), "duplicate --out");
                out = Some(PathBuf::from(value));
            }
            "--config" => {
                crate::cli_error::usage_ensure!(config.is_none(), "duplicate --config");
                let path = crate::brand::external_path(Path::new(value))?;
                let bytes = std::fs::read(path)
                    .with_context(|| format!("read controller config {value}"))?;
                config = Some(
                    serde_json::from_slice::<super::decision::Config>(&bytes)
                        .context("invalid controller config")?,
                );
            }
            _ => crate::cli_error::usage_bail!(
                "unknown propose option {name}; use crewdesk-hub orchestrator --help"
            ),
        }
    }
    planner::reject_execute(&execute_flags)?;
    let request = request.ok_or_else(|| {
        crate::cli_error::usage(
            "propose requires a request file, e.g. crewdesk-hub orchestrator propose request.json --out plan.json",
        )
    })?;
    let out = out.ok_or_else(|| {
        crate::cli_error::usage(
            "propose requires --out PLAN.json, e.g. crewdesk-hub orchestrator propose request.json --out plan.json",
        )
    })?;
    if let Some(config) = &config {
        super::decision::validate(config)?;
    }
    let (receipt, _) = planner::propose(&request, config.as_ref(), &out)?;
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        println!("{}", super::HELP);
        return Ok(());
    }
    if args[0] == "propose" {
        return propose(&args[1..]);
    }
    use crate::cli_error::{usage_bail, usage_ensure};
    let [action, path, flags @ ..] = args else {
        usage_bail!(
            "usage: crewdesk-hub orchestrator plan|run|status FILE [--execute], e.g. crewdesk-hub orchestrator plan plan.json"
        );
    };
    usage_ensure!(
        matches!(action.as_str(), "plan" | "run" | "status"),
        "unknown orchestrator command {action}; use crewdesk-hub orchestrator --help"
    );
    usage_ensure!(
        flags.is_empty() || (action == "run" && flags == ["--execute"]),
        "unexpected orchestrator option; use crewdesk-hub orchestrator --help"
    );
    usage_ensure!(
        action != "run" || flags == ["--execute"],
        "run requires --execute; use plan for a preview"
    );
    let (plan, mut state, state_path) = load(Path::new(path))?;
    // Lock the canonical state identity, including when a plan is reached through an alias.
    let lock_path = PathBuf::from(format!("{}.lock", state_path.display()));
    let _lock = if action == "run" {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .context("plan locked; inspect the owner process before removing a stale .lock")?;
        drop(file);
        Some(Lock(lock_path))
    } else {
        None
    };
    if action == "run" {
        // The prior process may have completed between our preview read and lock acquisition.
        state = load_state(&plan, &state.plan_sha256)?;
        execute(&plan, &mut state, &state_path)?;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "state":state,"budget_microusd":plan.budget_microusd,"accounted_and_reserved_microusd":total(&state)?,
            "tasks":plan.tasks,"agents":plan.agents,"execution_requested":action == "run"
        }))?
    );
    if action == "run" && state.tasks.values().any(|s| s.status != Status::Succeeded) {
        bail!("orchestration incomplete; inspect task state");
    }
    ensure!(
        action != "run" || total(&state)? <= plan.budget_microusd,
        "reported usage exceeded budget; no further tasks were admitted; inspect cost ledger"
    );
    Ok(())
}

/// Summary of plan execution progress, counts, and inter-agent messages for GUI or callers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub plan_sha256: String,
    pub total_tasks: usize,
    pub pending: usize,
    pub running: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub blocked: usize,
    pub charged_microusd: u64,
    pub messages: Vec<TaskMessage>,
}

pub fn summarize_state(state: &State) -> PlanSummary {
    let mut pending = 0;
    let mut running = 0;
    let mut succeeded = 0;
    let mut failed = 0;
    let mut blocked = 0;
    let mut charged_microusd = 0;

    for task_state in state.tasks.values() {
        match task_state.status {
            Status::Pending => pending += 1,
            Status::Running => running += 1,
            Status::Succeeded => succeeded += 1,
            Status::Failed => failed += 1,
            Status::Blocked => blocked += 1,
        }
        charged_microusd += task_state.charged_microusd;
    }

    PlanSummary {
        plan_sha256: state.plan_sha256.clone(),
        total_tasks: state.tasks.len(),
        pending,
        running,
        succeeded,
        failed,
        blocked,
        charged_microusd,
        messages: state.messages.clone(),
    }
}

/// Reads the plan state from disk without execution or mutation.
pub fn inspect_plan_state(plan_path: &Path) -> Result<PlanSummary> {
    let (_, state, _) = load(plan_path)?;
    Ok(summarize_state(&state))
}

/// Runs or previews a plan with an optional cooperative cancellation signal.
pub fn run_plan_with_cancel(
    plan_path: &Path,
    execute_flag: bool,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<PlanSummary> {
    let (plan, mut state, state_path) = load(plan_path)?;
    if execute_flag {
        let lock_path = PathBuf::from(format!("{}.lock", state_path.display()));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .context("plan locked; inspect the owner process before removing a stale .lock")?;
        drop(file);
        let _lock = Lock(lock_path);
        state = load_state(&plan, &state.plan_sha256)?;
        execute_with_cancel(&plan, &mut state, &state_path, cancel)?;
    }
    Ok(summarize_state(&state))
}

/// Convenience wrapper for GUI or callers running a plan with cancellation.
pub fn execute_plan(plan_path: &Path, cancel: Option<&AtomicBool>) -> Result<PlanSummary> {
    run_plan_with_cancel(plan_path, true, cancel)
}

/// Natural-language task compose request for GUI or orchestrator caller.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeRequest {
    pub objective: String,
    pub cwd: PathBuf,
    pub write_scopes: Vec<PathBuf>,
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub max_tasks: Option<usize>,
    #[serde(default)]
    pub budget_microusd: u64,
    #[serde(default)]
    pub router: Option<RouterConfig>,
}

/// Proposes a reviewable plan from a natural-language request.
/// Does NOT execute any task or shell command.
pub fn propose_plan(
    req: &ComposeRequest,
    controller_config: Option<&super::decision::Config>,
    out_plan: &Path,
) -> Result<(planner::Receipt, Plan)> {
    ensure!(!req.objective.trim().is_empty(), "objective is empty");
    ensure!(
        !req.agents.is_empty(),
        "compose requires at least one agent"
    );
    ensure!(
        !req.write_scopes.is_empty(),
        "compose requires write scopes"
    );

    let router = req.router.clone().unwrap_or_else(|| RouterConfig {
        command: vec![],
        timeout_ms: 30000,
        luna: None,
        models: vec![router::Model {
            id: "local-rule".into(),
            input_microusd_per_million: 0,
            output_microusd_per_million: 0,
        }],
    });

    let resolved_out =
        crate::brand::external_path(out_plan).map_err(|e| anyhow::anyhow!("out_plan: {e}"))?;

    let template = Plan {
        state_file: resolved_out.with_extension("state.json"),
        max_parallel: 4,
        budget_microusd: req.budget_microusd,
        router,
        agents: req.agents.clone(),
        tasks: vec![],
    };

    let planner_req = planner::Request {
        objective: req.objective.clone(),
        cwd: req.cwd.clone(),
        write_scopes: req.write_scopes.clone(),
        max_tasks: req.max_tasks,
        task_defaults: planner::Defaults::default(),
        template,
    };

    static COMPOSE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let out_dir = resolved_out
        .parent()
        .context("out_plan must have a parent directory")?;
    let file_stem = resolved_out
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|| "plan".into());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = COMPOSE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let req_temp = out_dir.join(format!(
        ".{file_stem}.req-compose-{}-{}-{}.tmp.json",
        std::process::id(),
        nanos,
        counter
    ));

    let req_bytes = serde_json::to_vec_pretty(&planner_req)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&req_temp)
        .with_context(|| format!("exclusive create temporary request {}", req_temp.display()))?;
    use std::io::Write;
    let write_result = file.write_all(&req_bytes);
    drop(file);

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(req_temp.clone());
    write_result?;
    planner::propose(&req_temp, controller_config, &resolved_out)
}

#[cfg(test)]
mod tests;
