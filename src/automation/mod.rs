//! Foreground automation engines. These commands do not require a Crew daemon.
pub mod decision;
pub mod decision_cli;
pub mod orchestrator;
pub mod process;
pub mod router;
pub mod workflow;

pub use decision::{
    CONTROLLER_EFFORT, CONTROLLER_EFFORTS, CONTROLLER_MODEL, CONTROLLER_MODELS, Config,
    ControllerStatus, Mode, controller_status, controller_status_from_path,
};
pub use orchestrator::{
    Agent, ComposeRequest, Plan, PlanSummary, Status, Task, TaskMessage, TaskState, execute_plan,
    inspect_plan_state, propose_plan, run_plan_with_cancel,
};

pub const HELP: &str = "\
crewdesk-hub orchestrator propose REQUEST.json --out PLAN.json [--config CONTROLLER.json]
crewdesk-hub orchestrator plan FILE
crewdesk-hub orchestrator run FILE --execute
crewdesk-hub orchestrator status FILE
crewdesk-hub decision status [--config FILE]
crewdesk-hub decision route|skills|retrieve|recall|remember|compress --input FILE|- [--config FILE] [--mode local|auto|luna]
    [--controller-model ID] [--controller-effort LEVEL]
crewdesk-hub workflow plan FILE
crewdesk-hub workflow advance FILE [--execute] [--allow-ci]
crewdesk-hub workflow run FILE [--execute] [--allow-ci] [--poll-ms N] [--timeout-ms N]

Plans are explicit JSON files. Execution, GitHub writes and hosted CI are opt-in.
propose writes one validated plan from a request and never executes it; review the file,
then run it separately with --execute.
See docs/team/automation/README.md for adapters, budgets, state and recovery.
Decision commands work offline by default; Luna is optional. See docs/team/automation/luna-decision.md.
Task decomposition and the gpt-6-luna high controller: docs/team/automation/luna-high-control.md.
Selectable control models (default gpt-6-luna/high; opt-in gpt-6.1-sol, gpt-6.1-terra,
gpt-6-astra at low/medium/high/xhigh/max): docs/team/automation/controller-models.md.
";
