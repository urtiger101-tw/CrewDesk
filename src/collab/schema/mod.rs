//! P0 frozen schemas for Crew CAR. Field names are part of the public JSON contract
//! documented in `docs/design/crew-car/schema.md`; add fields only with serde defaults.
mod agent;
mod event;
mod status;
mod task;

pub use agent::{AgentRecord, Provider};
pub use event::EventKind;
pub use status::TaskStatus;
pub use task::{Lease, Task, TaskSpec};

/// Schema version stored in the task store and returned by `collab schema`.
pub const SCHEMA_VERSION: u32 = 1;
/// Reserved Inbox sender used by the scheduler. No agent may register or send as it.
pub const SYSTEM_SENDER: &str = "crewdesk";
/// Pseudo agent id recorded when the human takes over or acts.
pub const HUMAN: &str = "human";
