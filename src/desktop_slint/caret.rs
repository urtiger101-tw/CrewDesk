//! Toolkit-free caret model: where the caret is, whether it blinks, and which glyph the
//! renderer should draw. Kept separate from the Slint view so the policy is unit tested.

/// A caret cell inside the pane's grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretCell {
    pub row: u16,
    pub col: u16,
}

/// What the renderer draws for a pane's caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caret {
    /// No caret at all: the PTY hid it (DECTCEM) or the pane is scrolled back.
    Hidden,
    /// A solid bar: the pane has the keyboard and the blink phase is "on".
    Solid,
    /// A hollow bar: the blink phase is "off".
    Off,
    /// A steady, dimmed bar: the pane does not have the keyboard.
    Unfocused,
}

/// The caret of one pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretState {
    /// The PTY cursor cell, already clamped to the pane's grid by the caller.
    pub row: u16,
    pub col: u16,
    /// The PTY cursor is visible (`visible` from the grid) and not scrolled back.
    pub visible: bool,
    pub focused: bool,
}

impl CaretState {
    /// The cell to paint in. vt100 allows the cursor one past the last column while a wrap is
    /// pending, so the PTY cursor is clamped here instead of at paint time.
    pub fn cell(&self, rows: u16, cols: u16) -> CaretCell {
        CaretCell {
            row: self.row.min(rows.saturating_sub(1)),
            col: self.col.min(cols.saturating_sub(1)),
        }
    }

    /// What to draw this instant. `on` is the blink phase: it flips every half period while
    /// the pane is focused, and a focused pane never draws a steady caret.
    pub fn draw(&self, on: bool) -> Caret {
        if !self.visible {
            return Caret::Hidden;
        }
        if !self.focused {
            return Caret::Unfocused;
        }
        if on { Caret::Solid } else { Caret::Off }
    }
}

/// The blink phase. It runs only while some pane is focused; an unfocused shell draws steady
/// carets and must not keep waking up to repaint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Blink {
    on: bool,
    running: bool,
}

impl Blink {
    /// Start or stop the phase to match the shell's focus. Returns true when a repaint is
    /// needed, i.e. when the phase restarted from "on" or a running phase stopped.
    pub fn set_running(&mut self, running: bool) -> bool {
        if self.running == running {
            return false;
        }
        self.running = running;
        self.on = true;
        true
    }

    /// One timer tick.
    pub fn tick(&mut self) -> bool {
        if !self.running {
            return false;
        }
        self.on = !self.on;
        true
    }

    pub fn on(self) -> bool {
        self.on
    }

    pub fn running(self) -> bool {
        self.running
    }

    /// A key press or a click on the pane restarts the "on" phase, so the caret is visible
    /// right after the user acts instead of staying mid-blink.
    pub fn restart(&mut self) -> bool {
        let changed = !self.on;
        self.on = true;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn focused() -> CaretState {
        CaretState {
            row: 3,
            col: 2,
            visible: true,
            focused: true,
        }
    }

    #[test]
    fn a_focused_pane_blinks_and_an_unfocused_one_is_steady() {
        let caret = focused();
        assert_eq!(caret.draw(true), Caret::Solid);
        assert_eq!(caret.draw(false), Caret::Off);
        let unfocused = CaretState {
            focused: false,
            ..caret
        };
        assert_eq!(unfocused.draw(true), Caret::Unfocused);
        assert_eq!(unfocused.draw(false), Caret::Unfocused);
    }

    #[test]
    fn a_hidden_ptt_cursor_is_never_drawn() {
        let hidden = CaretState {
            visible: false,
            ..focused()
        };
        assert_eq!(hidden.draw(true), Caret::Hidden);
        assert_eq!(hidden.draw(false), Caret::Hidden);
        assert_eq!(
            hidden.cell(24, 80),
            CaretCell { row: 3, col: 2 },
            "a hidden caret still reports the PTY cell"
        );
    }

    #[test]
    fn the_cell_is_clamped_to_the_grid() {
        let edge = CaretState {
            row: 24,
            col: 80,
            ..focused()
        };
        assert_eq!(
            edge.cell(24, 80),
            CaretCell { row: 23, col: 79 },
            "deferred wrap stays in the pane"
        );
        assert_eq!(
            edge.cell(0, 0),
            CaretCell { row: 0, col: 0 },
            "an empty grid cannot go negative"
        );
    }

    #[test]
    fn the_blink_phase_runs_only_while_focused() {
        let mut blink = Blink::default();
        assert!(!blink.running());
        assert!(!blink.tick(), "an idle phase does not repaint");

        assert!(blink.set_running(true), "focus starts the phase on");
        assert!(blink.running() && blink.on());
        assert!(blink.tick());
        assert!(!blink.on(), "the first tick turns the caret off");
        assert!(blink.tick());
        assert!(blink.on());

        assert!(blink.set_running(false), "losing focus stops the phase");
        assert!(!blink.tick(), "a stopped phase does not tick");
    }

    #[test]
    fn the_first_tick_after_focus_turns_the_caret_off_then_on_again() {
        // A 530 ms cycle: the caret is on for one half period and off for the next.
        let mut blink = Blink::default();
        blink.set_running(true);
        let phases: Vec<bool> = (0..4)
            .map(|_| blink.tick().then(|| blink.on()).unwrap())
            .collect();
        assert_eq!(phases, [false, true, false, true]);
    }

    #[test]
    fn user_activity_restarts_the_on_phase() {
        let mut blink = Blink::default();
        blink.set_running(true);
        blink.tick();
        assert!(!blink.on());
        assert!(blink.restart(), "a keystroke turns the caret back on");
        assert!(blink.on());
        assert!(!blink.restart(), "restarting while already on is free");
    }

    /// The phase can only blink if the view really drives it: a 530 ms timer must call the
    /// tick callback, or the caret stays on one frame forever.
    #[test]
    fn the_view_drives_the_blink_timer() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/main.slint");
        let source = std::fs::read_to_string(ui).expect("ui/main.slint");
        assert!(
            source.contains("interval: 530ms"),
            "the caret timer must blink every half period"
        );
        assert!(
            source.contains("AppLogic.caret-tick()"),
            "the caret timer must ask the host to flip the phase"
        );
    }
}
