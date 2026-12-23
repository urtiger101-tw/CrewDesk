//! Pane host loss. On Windows each pane is a ConPTY served by its own `conhost.exe`; when
//! that host dies (it can crash, for example while the window is resized) the pane's output
//! stream ends although the shell or the programs it started may still be running. Removing
//! the pane then would orphan them out of sight, so the pane is kept with a banner instead,
//! and closing it ends the surviving process tree.
use super::{Pane, State};
use std::time::Instant;

/// Why a pane is kept after its output stream ended: the processes still alive under it.
#[derive(Debug, Clone, PartialEq)]
pub struct HostLost {
    pub since: Instant,
    /// (pid, executable), the pane's root process first when it is still running
    pub(crate) survivors: Vec<crate::agent_detection::Survivor>,
}

impl State {
    /// The reader of pane `id` reached EOF. Close the pane as before when nothing under it
    /// is still running; otherwise keep it, marked host-lost.
    pub(crate) fn pane_host_ended(&mut self, id: usize) {
        let Some(p) = self.panes.get(&id) else {
            return;
        };
        if p.host_lost.is_some() {
            return;
        }
        // The root may have exited first; follow what was still running under it then.
        let observed = refreshed(p, p.root_exited.as_deref().unwrap_or_default());
        if observed.as_ref().is_some_and(Vec::is_empty) {
            self.pane_exited(id);
            return;
        }
        let survivors = observed.unwrap_or_else(|| {
            crate::log!("pane {id}: process identity unavailable; cleanup cannot be verified");
            Vec::new()
        });
        crate::log!("pane {id}: console host ended; still running {survivors:?}");
        self.events.record(
            "pane.host_lost",
            Some(id),
            serde_json::json!({ "processes": processes_json(&survivors) }),
        );
        if let Some(p) = self.panes.get_mut(&id) {
            p.root_exited = None;
            p.host_lost = Some(HostLost {
                since: Instant::now(),
                survivors,
            });
        }
        self.mark_dirty();
    }

    /// The pane's root process exited, but its console host may still serve the programs
    /// started under it (or may die a moment later). Close the pane as before when nothing
    /// under it runs; otherwise keep it live and remember the tree, so a later host EOF or
    /// the exit of an intermediate process cannot hide what is still running. Host loss
    /// itself is only ever concluded from the reader's EOF.
    pub(crate) fn pane_root_exited(&mut self, id: usize) {
        let Some(p) = self.panes.get(&id) else {
            return;
        };
        if p.host_lost.is_some() || p.root_exited.is_some() {
            return;
        }
        let observed = refreshed(p, &[]);
        if observed.as_ref().is_some_and(Vec::is_empty) {
            self.pane_exited(id);
            return;
        }
        let survivors = observed.unwrap_or_else(|| {
            crate::log!("pane {id}: process identity unavailable; cleanup cannot be verified");
            Vec::new()
        });
        crate::log!("pane {id}: root process exited; still running {survivors:?}");
        // The program status ends with the root process. Clear it while the root still
        // counts, so that the change of status is announced.
        self.clear_program_status(id);
        if let Some(p) = self.panes.get_mut(&id) {
            p.root_exited = Some(survivors);
        }
        self.autofocus_update(Instant::now());
        self.mark_dirty();
    }

    /// Housekeeping for panes whose host was lost or whose root exited: refresh what still
    /// runs under them, and close a pane once nothing does any more.
    pub(crate) fn reap_host_lost(&mut self) {
        let mut gone = vec![];
        let mut changed = false;
        for (id, p) in self.panes.iter_mut() {
            let known = match (&p.host_lost, &p.root_exited) {
                (Some(lost), _) => lost.survivors.clone(),
                (None, Some(known)) => known.clone(),
                (None, None) => continue,
            };
            let Some(now) = refreshed(p, &known) else {
                continue;
            };
            if now.is_empty() {
                // Nothing is left to end: forget the stale list so the close below cannot
                // terminate a pid the system has since handed to an unrelated process.
                p.host_lost = None;
                p.root_exited = None;
                gone.push(*id);
            } else if now != known {
                if let Some(lost) = p.host_lost.as_mut() {
                    lost.survivors = now;
                    changed = true;
                } else {
                    p.root_exited = Some(now);
                }
            }
        }
        for id in gone {
            self.pane_exited(id);
        }
        if changed {
            self.mark_dirty();
        }
    }
}

/// Refresh only from a captured root and exact identities seen earlier.
fn refreshed(
    p: &Pane,
    known: &[crate::agent_detection::Survivor],
) -> Option<Vec<crate::agent_detection::Survivor>> {
    crate::agent_detection::live_tree_with(p.root_identity.as_ref(), known)
}

pub(crate) fn processes_json(survivors: &[crate::agent_detection::Survivor]) -> serde_json::Value {
    survivors
        .iter()
        .map(|p| serde_json::json!({ "pid": p.identity.pid, "executable": p.executable }))
        .collect()
}

/// Termination is limited to individually verified identities; never hand a raw tree to taskkill.
pub(crate) fn kill_tree(p: &Pane) -> Result<(), String> {
    let known = match (&p.host_lost, &p.root_exited) {
        (Some(lost), _) => &lost.survivors,
        (None, Some(known)) => known,
        (None, None) => return Ok(()),
    };
    let Some(survivors) = refreshed(p, known) else {
        return Err("process identity or snapshot unavailable; descendants may remain".into());
    };
    #[cfg(windows)]
    let mut failures = Vec::new();
    #[cfg(windows)]
    for survivor in survivors.iter().rev() {
        if let Err(error) = crate::process_tree::terminate(&survivor.identity) {
            failures.push(format!(
                "{} ({}): {error}",
                survivor.executable, survivor.identity.pid
            ));
        }
    }
    #[cfg(not(windows))]
    let _ = survivors;
    #[cfg(windows)]
    if !failures.is_empty() {
        return Err(format!("descendants may remain: {}", failures.join(", ")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_json_lists_pid_and_executable() {
        let v = processes_json(&[
            crate::agent_detection::Survivor {
                identity: crate::process_tree::fixture(4, 1, "C:/private/codex.exe"),
                executable: "codex.exe".into(),
            },
            crate::agent_detection::Survivor {
                identity: crate::process_tree::fixture(9, 2, "C:/private/node.exe"),
                executable: "node.exe".into(),
            },
        ]);
        assert_eq!(
            v,
            serde_json::json!([
                {"pid": 4, "executable": "codex.exe"},
                {"pid": 9, "executable": "node.exe"}
            ])
        );
    }
}
