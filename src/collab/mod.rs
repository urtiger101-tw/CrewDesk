//! Crew CAR collaboration layer (P0-P2), resident in the daemon.
//! See `docs/design/crew-car.md`. Submodules: `schema` (P0 contract), `policy`, `lease`,
//! `state` (pure core), `registry`, `tasks`, `human`, `router`, `scheduler`, `adapters`,
//! `store` (durable), `cli` (argv -> Request), `daemon` (request handling + delivery).
mod adapters;
pub(crate) mod cli;
mod daemon;
mod human;
mod lease;
pub(crate) mod policy;
mod registry;
mod router;
mod scheduler;
pub(crate) mod schema;
mod state;
mod store;
mod tasks;
#[cfg(test)]
mod tests;

pub use daemon::{handle, tick};
pub use human::HumanOp;

use serde::{Deserialize, Serialize};

/// Every collab request. `caller` is the pane id from `CREWDESK_PANE_ID`; the daemon
/// resolves it to a verified identity, so a name argument never grants identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Schema,
    Agents,
    Register {
        caller: Option<usize>,
        provider: schema::Provider,
        role: String,
        capabilities: Vec<String>,
        max_parallel: u32,
    },
    Heartbeat {
        caller: Option<usize>,
        instance_id: String,
    },
    Create {
        caller: Option<usize>,
        spec: schema::TaskSpec,
    },
    List {
        status: Option<schema::TaskStatus>,
    },
    Get {
        task_id: String,
    },
    Claim {
        caller: Option<usize>,
        task_id: String,
    },
    Accept {
        caller: Option<usize>,
        task_id: String,
    },
    Progress {
        caller: Option<usize>,
        task_id: String,
        lease: String,
        blocked: bool,
        note: Option<String>,
    },
    Finish {
        caller: Option<usize>,
        task_id: String,
        lease: String,
        ok: bool,
        review: bool,
        note: Option<String>,
    },
    Review {
        caller: Option<usize>,
        task_id: String,
        approve: bool,
        note: Option<String>,
    },
    Human {
        caller: Option<usize>,
        task_id: String,
        op: HumanOp,
    },
}
