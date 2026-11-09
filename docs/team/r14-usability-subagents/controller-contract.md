# Central Controller & Task Assignment Contract (R14)

**Role**: P1 Implementer API Contract for P3 GUI Integration
**Date**: 2026-11-10
**Status**: IMPLEMENTED (Independent review pending; not self-approved)

---

## 1. Overview & Fallback Principles

The central controller is **OPTIONAL**. It provides natural-language task decomposition and agent coordination into reviewable plans.
- **Offline / Local Default**: When unconfigured or running in `local` mode, CrewDesk uses deterministic built-in rules without network requests, Node dependencies, or API keys.
- **No Silent Model Substitution**: If an external model adapter (`auto` or `luna`) is configured but fails, times out, or returns invalid output, CrewDesk never substitutes an unapproved paid model. In `auto` mode, it falls back to local rules with an explicit `fallback_reason`; in `luna` mode, it fails with a structured error.
- **Human-in-the-Loop Gate**: Natural-language input produces an inspectable, reviewable `Plan` (`propose_plan`). Execution requires explicit operator confirmation (`run_plan_with_cancel` with `execute: true`).
- **No Duplicate Dispatch**: Task states (`Pending`, `Running`, `Succeeded`, `Failed`, `Blocked`) are saved durably. Interrupted or unknown tasks are never re-dispatched automatically.
- **Bounded Coordination**: Parallelism (`max_parallel`), task count (maximum 12 tasks), and timeouts are strictly enforced.

---

## 2. Controller Configuration API

P3 GUI wires model selection and reasoning effort via `src/automation/decision`:

```rust
pub use crate::automation::decision::{
    Config as ControllerConfig,
    Mode as ControllerMode, // Local, Auto, Luna
    CONTROLLER_MODELS,     // ["gpt-6-luna", "gpt-6.1-sol", "gpt-6.1-terra", "gpt-6-astra"]
    CONTROLLER_EFFORTS,    // ["low", "medium", "high", "xhigh", "max"]
    CONTROLLER_MODEL,      // "gpt-6-luna" (default)
    CONTROLLER_EFFORT,     // "high" (default)
    ControllerStatus,
    controller_status,
    controller_status_from_path,
};
```

### Typed Status Query (Non-probing, Offline)
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerStatus {
    pub mode: ControllerMode,
    pub adapter_configured: bool,
    pub adapter_probed: bool,
    pub local_available: bool,
    pub fallback_on_adapter_failure: bool,
    pub fallback_mode: String,
    pub controller_model: String,
    pub controller_effort: String,
    pub controller_default_model: String,
    pub controller_default_effort: String,
    pub is_default: bool,
    pub controller_model_is_default: bool,
    pub controller_effort_is_default: bool,
    pub controller_models: Vec<String>,
    pub controller_efforts: Vec<String>,
    pub controller_endpoint: String,
    pub controller_probed: bool,
    pub worker_effort_field: String,
}

/// Reads controller status from an in-memory Config reference or defaults. Never calls external APIs.
pub fn controller_status(config: Option<&ControllerConfig>) -> ControllerStatus;

/// Reads controller status from an optional on-disk config file. Never calls external APIs.
pub fn controller_status_from_path(config_path: Option<&Path>) -> anyhow::Result<ControllerStatus>;
```

---

## 3. Natural-Language Task Composer & Plan Proposal

The operator inputs an objective and explicitly selects allowed agents, working directory, relative write scopes, and optional router settings.

### Typed Request
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeRequest {
    /// Human natural-language instruction.
    pub objective: String,
    /// Absolute working directory for the plan.
    pub cwd: PathBuf,
    /// Operator-approved relative write scopes (e.g. ["src", "tests"]).
    pub write_scopes: Vec<PathBuf>,
    /// Explicitly approved agents and their capabilities.
    pub agents: Vec<Agent>,
    /// Bounded maximum number of tasks (clamped to 1..12, default 12).
    #[serde(default)]
    pub max_tasks: Option<usize>,
    /// Budget limit in micro-USD (0 = local/unbudgeted).
    #[serde(default)]
    pub budget_microusd: u64,
    /// Optional router configuration (models and adapter).
    #[serde(default)]
    pub router: Option<RouterConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub capabilities: Vec<String>,
    pub command: Vec<String>,
}
```

### Proposal Entry Point
```rust
/// Proposes a reviewable plan from a natural-language request.
/// Writes `out_plan` and returns a receipt and the parsed Plan.
/// DOES NOT execute any task or command.
pub fn propose_plan(
    req: &ComposeRequest,
    controller_config: Option<&ControllerConfig>,
    out_plan: &Path,
) -> anyhow::Result<(planner::Receipt, Plan)>;
```

---

## 4. Execution, Inter-Agent Messages & State Observation

### Plan Execution & Control
```rust
/// Current execution status summary of an active or completed plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// Structured inspectable message passed between dependent tasks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskMessage {
    pub task_id: String,
    pub source_agent: String,
    pub target_agent: String,
    pub summary: String,
    pub timestamp_secs: u64,
}
```

### Execution Entry Points for GUI
1. `run_plan_with_cancel(plan_path: &Path, execute: bool, cancel: Option<&AtomicBool>) -> anyhow::Result<PlanSummary>`:
   - Primary execution engine.
   - Synchronously or asynchronously drives the plan DAG when `execute: true`.
   - Respects `max_parallel`.
   - Propagates succeeded dependency reports to downstream task inputs.
   - Appends to inspectable `TaskMessage` ledger.
   - If `cancel` is set, stops dispatching new tasks, drains in-flight active workers to durable completion (avoiding leaked `Running` states), and leaves undispatched tasks in `Pending` state for clean resumption.
2. `execute_plan(plan_path: &Path, cancel: Option<&AtomicBool>) -> anyhow::Result<PlanSummary>`:
   - Convenience alias invoking `run_plan_with_cancel(plan_path, true, cancel)`.
3. `inspect_plan_state(plan_path: &Path) -> anyhow::Result<PlanSummary>`:
   - Reads durable state from disk. Never mutates tasks.

---

## 5. Agent Stdin Envelope for Dependent Tasks

When a dependent task runs, its stdin JSON envelope includes the structured messages from all upstream tasks it depends on:

```json
{
  "task": {
    "id": "refactor_auth",
    "capability": "code",
    "prompt": "Update token verification",
    "cwd": "D:\\CrewDesk",
    "write_scopes": ["src/auth"],
    "depends_on": ["spec_review"]
  },
  "model": "local-rule",
  "agent": "implementer",
  "dependencies": [
    {
      "taskId": "spec_review",
      "sourceAgent": "reviewer",
      "targetAgent": "implementer",
      "status": "succeeded",
      "summary": "Verified signature spec in auth/mod.rs:55"
    }
  ]
}
```

---

## 6. Matrix of Fallback Behaviors

| Situation | Behavior | UI Presentation |
|---|---|---|
| No controller config / `mode: "local"` | Built-in offline heuristics generate tasks | Mode: Local (offline) |
| Adapter binary / node missing | Auto: fallback to Local with reason; Luna: fail gracefully | Banner: "Controller unavailable (adapter not found); using local rules" |
| Adapter timeout (>60s) | Aborted safely, no orphaned processes, fallback to Local | Banner: "Controller timed out; using local rules" |
| Invalid JSON / schema mismatch | Refused safely; fallback to Local | Banner: "Controller response malformed; using local rules" |
| Mid-run worker failure | Dependent tasks become `Blocked`; independent tasks complete | Task list shows Failed / Blocked; operator can inspect |
| User clicks Stop / Cancel | Active workers drained to completion; undispatched tasks stay `Pending` | Plan shows Paused; operator may resume without replaying succeeded tasks |
