use serde::{Deserialize, Serialize};

/// Task state machine. Every mutation must pass [`TaskStatus::can_move`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Assigned,
    Accepted,
    Running,
    Blocked,
    Review,
    Succeeded,
    Failed,
    RecoveryRequired,
    Canceled,
}

impl TaskStatus {
    pub fn parse(value: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(value.into())).ok()
    }

    pub fn terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Canceled)
    }

    /// Statuses that occupy an agent slot and its write scopes.
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Assigned | Self::Accepted | Self::Running | Self::Blocked
        )
    }

    /// Agent/scheduler transitions from the frozen P0 state diagram.
    pub fn can_move(self, to: Self) -> bool {
        use TaskStatus::*;
        matches!(
            (self, to),
            (Queued, Assigned)
                | (Queued, Accepted)
                | (Assigned, Accepted)
                | (Assigned, Queued)
                | (Accepted, Running)
                | (Running, Blocked)
                | (Blocked, Running)
                | (Running, Review)
                | (Running, Succeeded)
                | (Running, Failed)
                | (Accepted, Failed)
                | (Blocked, Failed)
                | (Review, Succeeded)
                | (Review, Queued)
                | (Failed, Queued)
                | (Accepted, RecoveryRequired)
                | (Running, RecoveryRequired)
                | (Blocked, RecoveryRequired)
                | (RecoveryRequired, Queued)
                | (RecoveryRequired, Failed)
        )
    }

    /// Human overrides: any non-terminal task can be pulled back or canceled.
    pub fn human_can_move(self, to: Self) -> bool {
        (!self.terminal() && matches!(to, Self::Queued | Self::Canceled)) || self.can_move(to)
    }
}

#[cfg(test)]
mod tests {
    use super::TaskStatus::*;

    #[test]
    fn frozen_transitions() {
        assert!(Queued.can_move(Assigned));
        assert!(Assigned.can_move(Queued));
        assert!(Running.can_move(RecoveryRequired));
        assert!(!Queued.can_move(Succeeded));
        assert!(!Succeeded.can_move(Queued));
        assert!(!Assigned.can_move(Running));
        assert!(Running.human_can_move(Queued));
        assert!(!Canceled.human_can_move(Queued));
        assert_eq!(
            super::TaskStatus::parse("recovery_required"),
            Some(RecoveryRequired)
        );
    }
}
