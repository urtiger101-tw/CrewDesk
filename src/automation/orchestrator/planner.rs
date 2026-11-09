//! Advisory task decomposition for `orchestrator propose`.
//!
//! The caller owns everything that could cost money, change directories or execute a command:
//! the plan template (`agents` argv, `router` models/prices, budget, `max_parallel`,
//! `state_file`), the approved write scopes, and the task defaults. The control model only
//! proposes tasks. The produced plan is validated with the same rules the scheduler uses and
//! is never executed here.
use super::{Plan, Task, validate};
use crate::automation::decision::{self, Config, Kind, Mode};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

const MAX_TASKS_LIMIT: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    #[serde(default = "default_tokens")]
    pub input_tokens: u64,
    #[serde(default = "default_tokens")]
    pub output_tokens: u64,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_tokens() -> u64 {
    1_000
}
fn default_timeout() -> u64 {
    60_000
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            input_tokens: default_tokens(),
            output_tokens: default_tokens(),
            timeout_ms: default_timeout(),
        }
    }
}

/// Caller-supplied request. `template` is a normal plan with an empty task list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub objective: String,
    pub cwd: PathBuf,
    pub write_scopes: Vec<PathBuf>,
    #[serde(default)]
    pub max_tasks: Option<usize>,
    #[serde(default)]
    pub task_defaults: Defaults,
    pub template: Plan,
}

/// One proposed task, as returned by the control model and re-validated here.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProposedTask {
    id: String,
    capability: String,
    prompt: String,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    write_scopes: Vec<PathBuf>,
    #[serde(default)]
    priority: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    tasks: Vec<ProposedTask>,
    #[serde(default, rename = "considered")]
    _considered: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub out: String,
    #[serde(skip)]
    pub out_path: PathBuf,
    pub mode: Mode,
    pub source: String,
    pub calls: u64,
    pub tasks: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    pub execution_requested: bool,
}

fn relative_scope(scope: &Path) -> bool {
    !scope.as_os_str().is_empty()
        && !scope.is_absolute()
        && scope
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

fn capabilities(template: &Plan) -> Vec<String> {
    let mut seen = BTreeSet::new();
    template
        .agents
        .iter()
        .flat_map(|agent| agent.capabilities.iter())
        .filter(|capability| !capability.trim().is_empty() && seen.insert((*capability).clone()))
        .cloned()
        .collect()
}

/// Reads and validates the request, then writes a new plan file without executing anything.
pub fn propose(
    request_path: &Path,
    config: Option<&Config>,
    out_path: &Path,
) -> Result<(Receipt, Plan)> {
    let request_path = bound(request_path, "orchestrate request")?;
    let bytes = std::fs::read(&request_path)
        .with_context(|| format!("read orchestrate request {}", request_path.display()))?;
    let request: Request = serde_json::from_slice(&bytes).context("invalid orchestrate request")?;
    let (plan, receipt) = build(&request_path, &request, config, out_path)?;
    write_plan(&receipt.out_path, &plan)?;
    Ok((receipt, plan))
}

/// One explicit file boundary, reusing the packaged path rules instead of a new sandbox.
fn bound(path: &Path, name: &str) -> Result<PathBuf> {
    crate::brand::external_path(path).map_err(|error| anyhow::anyhow!("{name}: {error}"))
}

fn same_path(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

/// Model result plus the caller's template and defaults. Every failure here (parse, compose,
/// scheduler validation) is a model-attempt failure, so `auto` can fall back as a whole.
fn attempt(
    template: &Plan,
    request: &Request,
    cwd: &Path,
    proposal: Proposal,
    max_tasks: usize,
) -> Result<Plan> {
    let plan = compose(template, request, cwd, proposal, max_tasks)?;
    validate(&plan).context("proposed plan is not schedulable")?;
    Ok(plan)
}

fn build(
    request_path: &Path,
    request: &Request,
    config: Option<&Config>,
    out_path: &Path,
) -> Result<(Plan, Receipt)> {
    ensure!(
        !request.objective.trim().is_empty(),
        "objective must not be empty"
    );
    ensure!(
        !request.write_scopes.is_empty(),
        "write_scopes must approve at least one cwd-relative scope"
    );
    for scope in &request.write_scopes {
        ensure!(
            relative_scope(scope),
            "write_scopes must be relative paths without .."
        );
    }
    ensure!(
        request.template.tasks.is_empty(),
        "template.tasks must be empty; tasks come from the proposal"
    );
    let base = request_path
        .parent()
        .context("orchestrate request directory")?;
    let cwd = bound(&base.join(&request.cwd), "cwd")?;
    ensure!(cwd.is_dir(), "cwd must be an existing directory");
    let state_file = resolve_state_file(base, &request.template.state_file)?;
    let out = resolve_out(out_path)?;
    ensure!(
        !same_path(&out, &state_file),
        "--out must differ from template.state_file"
    );
    ensure!(
        !same_path(&out, request_path),
        "--out must differ from the request file"
    );
    // A new proposal must not adopt an existing plan state. The scheduler hashes the plan it
    // was started with, so a pre-existing state would reject this plan on the next command.
    ensure!(
        !state_file.exists(),
        "template.state_file already exists; choose a new state file for a new plan"
    );
    ensure!(
        !out.exists(),
        "--out already exists (refusing to overwrite)"
    );
    let template = Plan {
        state_file,
        ..request.template.clone()
    };
    // The template must already describe a runnable scheduler plan apart from its tasks.
    let caps = capabilities(&request.template);
    ensure!(
        !caps.is_empty(),
        "template.agents must declare at least one capability"
    );
    let max_tasks = request
        .max_tasks
        .unwrap_or(MAX_TASKS_LIMIT)
        .clamp(1, MAX_TASKS_LIMIT);
    let mode = config.map_or(Mode::Local, |config| config.mode);
    // Reject invalid caller-owned execution settings before a controller can see the task.
    // Reuse this validated plan for local mode and any automatic fallback.
    let local_plan = attempt(
        &template,
        request,
        &cwd,
        fallback_proposal(request, &caps),
        max_tasks,
    )?;

    let (plan, source, calls, controller, fallback) = match config {
        None
        | Some(Config {
            mode: Mode::Local, ..
        }) => (local_plan, "rules".to_owned(), 0, (None, None), None),
        Some(config) => {
            let (controller_model, controller_effort) = decision::controller_selection(config)?;
            let payload = json!({
                "objective": &request.objective,
                "capabilities": &caps,
                "writeScopes": request.write_scopes.iter().map(|s| s.to_string_lossy()).collect::<Vec<_>>(),
                "maxTasks": max_tasks,
            });
            let body = serde_json::to_vec(&json!({
                "kind": "orchestrate",
                "input": payload,
                "mode": config.mode,
                "controller": {"model": controller_model, "effort": controller_effort},
            }))?;
            // The whole model attempt - transport, envelope, proposal shape, caller boundaries
            // and scheduler validation - shares one fallback boundary.
            let attempted =
                decision::exchange(config, Kind::Orchestrate, &body, &cwd).and_then(|decision| {
                    let proposal = parse_proposal(&decision.result).context("invalid proposal")?;
                    let plan = attempt(&template, request, &cwd, proposal, max_tasks)?;
                    Ok((plan, decision))
                });
            match attempted {
                Ok((plan, decision)) => (
                    plan,
                    decision.source,
                    decision.calls,
                    (decision.controller_model, decision.controller_effort),
                    decision.error,
                ),
                Err(failure) if config.mode == Mode::Auto => (
                    local_plan,
                    "rules".to_owned(),
                    0,
                    (None, None),
                    Some(format!("{failure:#}")),
                ),
                Err(failure) => return Err(failure),
            }
        }
    };

    let receipt = Receipt {
        out: out.display().to_string(),
        out_path: out,
        mode,
        source,
        calls,
        tasks: plan.tasks.iter().map(|task| task.id.clone()).collect(),
        controller_model: controller.0,
        controller_effort: controller.1,
        fallback_reason: fallback,
        execution_requested: false,
    };
    Ok((plan, receipt))
}

fn resolve_state_file(base: &Path, declared: &Path) -> Result<PathBuf> {
    let joined = if declared.is_absolute() {
        declared.to_path_buf()
    } else {
        base.join(declared)
    };
    let resolved = bound(&joined, "template.state_file")?;
    ensure!(
        resolved.parent().is_some_and(|parent| parent.is_dir()),
        "template.state_file parent must exist"
    );
    Ok(resolved)
}

fn resolve_out(path: &Path) -> Result<PathBuf> {
    ensure!(path.file_name().is_some(), "--out needs a filename");
    let resolved = bound(path, "--out")?;
    ensure!(
        resolved.parent().is_some_and(|parent| parent.is_dir()),
        "--out parent must exist"
    );
    Ok(resolved)
}

fn fallback_proposal(request: &Request, caps: &[String]) -> Proposal {
    Proposal {
        tasks: vec![ProposedTask {
            id: "task-1".into(),
            capability: caps[0].clone(),
            prompt: request.objective.trim().to_owned(),
            depends_on: Vec::new(),
            write_scopes: request.write_scopes.clone(),
            priority: 0,
        }],
        _considered: 1,
    }
}

fn parse_proposal(value: &Value) -> Result<Proposal> {
    let proposal: Proposal = serde_json::from_value(value.clone())?;
    ensure!(!proposal.tasks.is_empty(), "proposal contains no task");
    Ok(proposal)
}

/// Applies the caller's template and defaults to the proposal, then checks every model-supplied
/// field against the caller's own boundaries. Nothing here executes or writes besides the plan.
fn compose(
    template: &Plan,
    request: &Request,
    cwd: &Path,
    proposal: Proposal,
    max_tasks: usize,
) -> Result<Plan> {
    ensure!(
        proposal.tasks.len() <= max_tasks,
        "proposal exceeds max_tasks"
    );
    let caps: BTreeSet<String> = capabilities(template).into_iter().collect();
    let approved: BTreeSet<PathBuf> = request.write_scopes.iter().cloned().collect();
    let mut ids = BTreeSet::new();
    let mut tasks = Vec::with_capacity(proposal.tasks.len());
    for task in &proposal.tasks {
        let id = task.id.trim();
        ensure!(!id.is_empty(), "task id must not be empty");
        ensure!(ids.insert(id.to_owned()), "task IDs must be unique");
        ensure!(
            caps.contains(&task.capability),
            "task {id} uses a capability no agent offers"
        );
        ensure!(
            !task.prompt.trim().is_empty(),
            "task {id} prompt must not be empty"
        );
        ensure!(
            !task.write_scopes.is_empty(),
            "task {id} requires at least one approved write scope"
        );
        let mut scopes = Vec::with_capacity(task.write_scopes.len());
        for scope in &task.write_scopes {
            ensure!(
                relative_scope(scope),
                "task {id} scope must be a relative path without .."
            );
            ensure!(
                approved.contains(scope),
                "task {id} scope was not approved by the caller"
            );
            if !scopes.contains(scope) {
                scopes.push(scope.clone());
            }
        }
        let mut depends_on = Vec::with_capacity(task.depends_on.len());
        for dependency in &task.depends_on {
            ensure!(
                !depends_on.contains(dependency),
                "task {id} repeats a dependency"
            );
            depends_on.push(dependency.clone());
        }
        ensure!(
            !task.depends_on.iter().any(|dependency| dependency == id),
            "task {id} cannot depend on itself"
        );
        tasks.push(Task {
            id: id.to_owned(),
            capability: task.capability.clone(),
            prompt: task.prompt.clone(),
            cwd: cwd.to_path_buf(),
            write_scopes: scopes,
            depends_on,
            priority: task.priority,
            input_tokens: request.task_defaults.input_tokens,
            output_tokens: request.task_defaults.output_tokens,
            timeout_ms: request.task_defaults.timeout_ms,
        });
    }
    Ok(Plan {
        state_file: template.state_file.clone(),
        max_parallel: template.max_parallel,
        budget_microusd: template.budget_microusd,
        router: template.router.clone(),
        agents: template.agents.clone(),
        tasks,
    })
}

/// Creates the plan file exclusively: an existing file is never overwritten.
fn write_plan(path: &Path, plan: &Plan) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(plan)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("create plan {} (refusing to overwrite)", path.display()))?;
    use std::io::Write;
    if let Err(error) = file.write_all(&bytes) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error).context("write plan");
    }
    Ok(())
}

/// Refuses any execution attempt: proposing produces a plan file, nothing more.
pub fn reject_execute(flags: &[String]) -> Result<()> {
    ensure!(
        !flags.iter().any(|flag| flag == "--execute"),
        "orchestrator propose never executes; run the produced plan with --execute after review"
    );
    Ok(())
}

#[cfg(test)]
mod controller_tests;
#[cfg(test)]
mod tests;
