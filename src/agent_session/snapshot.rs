//! Bounded viewer frames: the tail of each transcript, trimmed to a byte budget.
use super::Store;
use super::store::is_terminal;
use super::text::cap_bytes;
use crewdesk_proto::agent_session::{MAX_SNAPSHOT_ENTRIES, SNAPSHOT_BUDGET_BYTES, Snapshot};

/// Permission detail kept when even entry-less sessions do not fit the budget.
const SHORT_DETAIL_BYTES: usize = 256;

pub(super) fn build(store: &Store, daemon_epoch: &str, frame_bytes: usize) -> Snapshot {
    let mut snapshot = tail(store, daemon_epoch);
    fit(&mut snapshot, frame_bytes.min(SNAPSHOT_BUDGET_BYTES));
    snapshot
}

/// The untrimmed tail of every session: cheap enough to take under the hub lock, unlike
/// [`fit`], which serializes the snapshot repeatedly.
pub(super) fn tail(store: &Store, daemon_epoch: &str) -> Snapshot {
    Snapshot {
        daemon_epoch: cap_bytes(daemon_epoch.to_owned(), 256),
        revision: store.revision(),
        sessions: store
            .sessions
            .iter()
            .map(|r| r.view(MAX_SNAPSHOT_ENTRIES))
            .collect(),
    }
}

fn size(snapshot: &Snapshot) -> usize {
    serde_json::to_vec(snapshot).map_or(usize::MAX, |v| v.len())
}

/// Trim `snapshot` until it serializes to at most `budget` bytes: oldest entries first, taken
/// from the session with the most entry bytes; then permission details; then whole sessions,
/// ended ones before live ones. Every trimmed session gets `truncated`.
pub(super) fn fit(snapshot: &mut Snapshot, budget: usize) {
    let mut total = size(snapshot);
    if total <= budget {
        return;
    }
    let mut sizes: Vec<Vec<usize>> = snapshot
        .sessions
        .iter()
        .map(|s| {
            s.entries
                .iter()
                .map(|e| serde_json::to_vec(e).map_or(0, |v| v.len()))
                .collect()
        })
        .collect();
    let mut sums: Vec<usize> = sizes.iter().map(|s| s.iter().sum()).collect();
    // Subtracting only each entry's own bytes (not its comma) keeps `total` an upper bound.
    while total > budget {
        let Some((index, _)) = sums
            .iter()
            .enumerate()
            .filter(|(_, sum)| **sum > 0)
            .max_by_key(|(_, sum)| **sum)
        else {
            break;
        };
        let session = &mut snapshot.sessions[index];
        if session.entries.is_empty() {
            sums[index] = 0;
            continue;
        }
        session.entries.remove(0);
        session.truncated = true;
        let cut = sizes[index].remove(0);
        sums[index] -= cut;
        total = total.saturating_sub(cut);
    }
    total = size(snapshot);
    if total > budget {
        for session in &mut snapshot.sessions {
            for pending in &mut session.pending {
                pending.detail = cap_bytes(std::mem::take(&mut pending.detail), SHORT_DETAIL_BYTES);
            }
        }
        total = size(snapshot);
    }
    while total > budget && !snapshot.sessions.is_empty() {
        let index = snapshot
            .sessions
            .iter()
            .position(|s| is_terminal(s.state))
            .unwrap_or(0);
        snapshot.sessions.remove(index);
        total = size(snapshot);
    }
}
