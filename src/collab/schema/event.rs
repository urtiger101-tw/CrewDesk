/// Event kinds recorded in the daemon event journal. Payloads never carry lease tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    AgentRegistered,
    TaskCreated,
    TaskOffered,
    TaskAccepted,
    TaskProgress,
    TaskFinished,
    TaskLeaseExpired,
    TaskHuman,
    TaskGuard,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AgentRegistered => "collab.agent.registered",
            Self::TaskCreated => "collab.task.created",
            Self::TaskOffered => "collab.task.offered",
            Self::TaskAccepted => "collab.task.accepted",
            Self::TaskProgress => "collab.task.progress",
            Self::TaskFinished => "collab.task.finished",
            Self::TaskLeaseExpired => "collab.task.lease_expired",
            Self::TaskHuman => "collab.task.human",
            Self::TaskGuard => "collab.task.guard",
        }
    }
}
