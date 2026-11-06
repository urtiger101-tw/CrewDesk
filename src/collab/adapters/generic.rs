use super::{Adapter, fit, quoted_title};
use crate::collab::schema::{Provider, Task};

/// Machine-readable single line for any other agent or script.
pub struct Generic;

impl Adapter for Generic {
    fn provider(&self) -> Provider {
        Provider::Generic
    }
    fn envelope(&self, task: &Task) -> String {
        fit(format!(
            "crew-task v1 accept={id} priority={p} title={title}",
            id = task.task_id,
            p = task.spec.priority,
            title = quoted_title(task),
        ))
    }
}
