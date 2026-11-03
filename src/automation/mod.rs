//! Foreground automation engines. These commands do not require a Crew daemon.
pub mod orchestrator;
pub mod process;
pub mod router;
pub mod workflow;

pub const HELP: &str = "\
crewdesk-cli orchestrator plan FILE
crewdesk-cli orchestrator run FILE --execute
crewdesk-cli orchestrator status FILE
crewdesk-cli workflow plan FILE
crewdesk-cli workflow advance FILE [--execute] [--allow-ci]
crewdesk-cli workflow run FILE [--execute] [--allow-ci] [--poll-ms N] [--timeout-ms N]

Plans are explicit JSON files. Execution, GitHub writes and hosted CI are opt-in.
See docs/team/automation/README.md for adapters, budgets, state and recovery.
";
