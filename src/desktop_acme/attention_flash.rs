//! When the taskbar button should flash because an agent started to wait for the user.
//! Pure: the host feeds it what each publish reports; nothing here touches a window.
use crate::desktop_protocol::PaneState;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Shortest gap between two flashes for the same pane or tab.
pub const COOLDOWN: Duration = Duration::from_secs(5);

/// What is being watched. The daemon reports panes for the visible tab only, so every
/// other tab is watched through its combined state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Watched {
    Pane(u64),
    Tab(u64),
}

#[derive(Default)]
pub struct AttentionFlash {
    /// Hub and daemon epoch the remembered states belong to; `None` = not connected.
    scope: Option<(String, String)>,
    states: HashMap<Watched, PaneState>,
    flashed: HashMap<Watched, Instant>,
    flashing: bool,
}

impl AttentionFlash {
    /// Take one publish. `scope` is the hub and daemon epoch, or `None` while not
    /// connected, which forgets every state: the first publish after attaching or
    /// reconnecting is only a baseline, as is the first sight of a pane or tab.
    /// `looking` (the window has focus and is not minimised) is asked only when something
    /// newly needs the user. Returns true when the button should flash.
    pub fn observe(
        &mut self,
        scope: Option<(&str, &str)>,
        samples: impl IntoIterator<Item = (Watched, PaneState)>,
        looking: impl FnOnce() -> bool,
        now: Instant,
    ) -> bool {
        let Some((hub, epoch)) = scope else {
            self.scope = None;
            self.states.clear();
            return false;
        };
        if !self
            .scope
            .as_ref()
            .is_some_and(|(h, e)| h == hub && e == epoch)
        {
            self.scope = Some((hub.to_owned(), epoch.to_owned()));
            self.states.clear();
            self.flashed.clear();
        }
        let mut next = HashMap::new();
        let mut waiting = Vec::new();
        for (key, state) in samples {
            let changed = self.states.get(&key).is_some_and(|old| *old != state);
            if changed && matches!(state, PaneState::Blocked | PaneState::Done) {
                waiting.push(key);
            }
            next.insert(key, state);
        }
        self.states = next;
        if waiting.is_empty() || looking() {
            return false;
        }
        self.flashed
            .retain(|_, at| now.saturating_duration_since(*at) < COOLDOWN);
        let mut start = false;
        for key in waiting {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.flashed.entry(key) {
                slot.insert(now);
                start = true;
            }
        }
        self.flashing |= start;
        start
    }

    /// The user is back. True when a flash was started and has to be stopped.
    pub fn stop(&mut self) -> bool {
        std::mem::take(&mut self.flashing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PaneState::{Blocked, Done, Idle, Working};

    const PANE: Watched = Watched::Pane(1);
    const SCOPE: Option<(&str, &str)> = Some(("local", "e1"));

    fn away(flash: &mut AttentionFlash, state: PaneState, now: Instant) -> bool {
        flash.observe(SCOPE, [(PANE, state)], || false, now)
    }

    #[test]
    fn only_a_change_to_blocked_or_done_flashes() {
        let mut flash = AttentionFlash::default();
        let start = Instant::now();
        assert!(!away(&mut flash, Blocked, start), "first attach");
        assert!(!away(&mut flash, Blocked, start), "no change");
        assert!(!away(&mut flash, Working, start));
        assert!(!away(&mut flash, Idle, start));
        assert!(away(&mut flash, Done, start));
        assert!(away(&mut flash, Blocked, start + COOLDOWN));
        // A pane or tab seen for the first time is a baseline, not a change.
        assert!(!flash.observe(
            SCOPE,
            [(PANE, Blocked), (Watched::Tab(9), Blocked)],
            || false,
            start + COOLDOWN * 3,
        ));
    }

    #[test]
    fn reconnecting_restarting_and_switching_hubs_only_take_a_baseline() {
        let start = Instant::now();
        for next in [
            Some(("local", "e1")),
            Some(("local", "e2")),
            Some(("lan", "e1")),
        ] {
            let mut flash = AttentionFlash::default();
            away(&mut flash, Working, start);
            if next == SCOPE {
                assert!(!flash.observe(None, [(PANE, Working)], || false, start));
            }
            assert!(
                !flash.observe(next, [(PANE, Blocked)], || false, start),
                "{next:?}"
            );
        }
    }

    #[test]
    fn nothing_while_the_user_is_looking_and_no_late_flash_afterwards() {
        let mut flash = AttentionFlash::default();
        let start = Instant::now();
        away(&mut flash, Working, start);
        assert!(!flash.observe(SCOPE, [(PANE, Blocked)], || true, start));
        assert!(!away(&mut flash, Blocked, start), "seen already");
        assert!(!flash.stop(), "nothing to stop");
        // The window is asked only when something newly needs the user.
        assert!(!flash.observe(SCOPE, [(PANE, Blocked)], || panic!("asked"), start));
    }

    #[test]
    fn each_pane_has_its_own_five_second_cooldown() {
        let mut flash = AttentionFlash::default();
        let start = Instant::now();
        let other = Watched::Pane(2);
        let mut both = |a, b, at| flash.observe(SCOPE, [(PANE, a), (other, b)], || false, at);
        assert!(!both(Working, Working, start));
        assert!(both(Done, Working, start));
        assert!(!both(Working, Working, start));
        let soon = start + COOLDOWN - Duration::from_millis(1);
        assert!(!both(Done, Working, soon), "same pane inside 5 s");
        assert!(both(Done, Blocked, soon), "another pane is not held back");
        assert!(!both(Working, Blocked, start + COOLDOWN));
        assert!(both(Done, Blocked, start + COOLDOWN));
    }

    #[test]
    fn a_started_flash_is_stopped_once() {
        let mut flash = AttentionFlash::default();
        let start = Instant::now();
        away(&mut flash, Working, start);
        assert!(away(&mut flash, Blocked, start));
        assert!(flash.stop());
        assert!(!flash.stop());
    }
}
