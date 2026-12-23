//! Immediate-mode drawing context for the shell chrome. Every interactive element draws
//! itself and registers a hit region in the same call, so painting and hit-testing can
//! never disagree about where a control is.
use super::paint::{self, Painter, TextSpec};
use super::theme;
use acme_core::{Color, Scene};
use acme_theme::{Theme, ThemeColor};

/// What a click on a chrome element asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    /// Titlebar button / shortcut: Expanded <-> Rail, Hidden -> Expanded.
    ToggleSidebar,
    /// Set an explicit sidebar mode (collapse `«`, expand `»`, menu Hide/Show).
    SetSidebar(super::model::SidebarMode),
    NewTab,
    NewPane,
    NewPaneAt(u64),
    CopyPane(u64),
    PastePane(u64),
    RenameTab(u64),
    RenameWorkspace(u64),
    ToggleAutofocus,
    ToggleLanguage,
    OpenAbout,
    OpenSettings,
    OpenMachines,
    OpenLan,
    Lan(super::lan::Action),
    OpenQuit,
    OpenRestartHub,
    ConfirmRestartHub,
    /// Close whichever dialog is open.
    CloseDialog,
    /// Open the status bar's message in full.
    ShowNotice,
    /// Clear the message that dialog shows.
    DismissNotice,
    QuitAll,
    SubmitRename,
    SwitchTab(u64),
    /// Select a workspace using one of its existing tabs.
    SelectWorkspace(u64),
    Layout(&'static str),
    /// Snap (magnetic) pane mode: frames touch, with no empty strip between panes.
    ToggleSnap,
    FocusAgent {
        tab_id: u64,
        pane_id: u64,
    },
    Resume(String),
    RefreshSessions,
    ToggleRecent,
    /// Pane frame outside the grid (header, border): focus only.
    FocusPane(u64),
    /// The terminal grid of a pane: pointer events map to cells.
    PaneBody(u64),
    /// Scrollback control; never forwards mouse events to the terminal application.
    PaneScrollbar(u64),
    /// Expand or collapse a sidebar tree node.
    ToggleNode(super::model::NodeKey),
    /// Ask to close a pane (opens the confirmation dialog).
    ClosePane(u64),
    /// Confirmed close from the dialog.
    ConfirmClosePane(u64),
    /// Jump to the next pane whose agent is waiting for the user.
    NextAttention,
    /// Terminal font zoom: +1 larger, -1 smaller, 0 reset.
    FontZoom(i8),
    /// Move keyboard focus to the neighbouring pane.
    FocusDirection(Direction),
    /// Move a divider of the focused pane by a small cell step.
    ResizeDirection(Direction),
    /// Ask to close the focused pane (keyboard shortcut; same dialog as the × button).
    CloseFocusedPane,
    /// Next (`true`) or previous tab of the workspace.
    CycleTab(bool),
    /// A dialog card swallows clicks so they do not reach the backdrop.
    Swallow,
    // r11 WT-style titlebar (docs/team/r11-hub-titlebar/spec-titlebar.md B4).
    /// Caption button: minimize the window.
    WindowMinimize,
    /// Caption button or titlebar double-click: maximize or restore.
    WindowToggleMaximize,
    /// Caption button: close the window (the daemon keeps running).
    WindowClose,
    /// Empty titlebar area: drag to move. Never dispatched through `run_action`.
    TitleDrag,
    /// Ask to close a tab (tab × or middle click; opens the confirmation dialog).
    CloseTab(u64),
    /// Confirmed close from the dialog.
    ConfirmCloseTab(u64),
    /// `▾` next to `+`: open or close the new-tab menu.
    ToggleNewTabMenu,
    /// `⋯`: open or close the overflow menu.
    ToggleOverflowMenu,
    /// Invisible backdrop behind an open menu.
    CloseMenu,
    /// New-tab menu entry, by `NewTabEntry::id`.
    NewTabFrom(String),
    /// Menu row by index (keyboard Enter or click).
    SelectMenuItem(usize),
    /// Put away a subagent card that cannot expect a terminal event.
    DismissSubagent(super::subagent_float::FloatKey),
    /// A subagent card's body: inert on click; the wheel moves its text.
    SubagentCard {
        key: super::subagent_float::FloatKey,
        rows: usize,
        columns: usize,
    },
    /// Drag the floating view without moving or focusing its parent terminal.
    SubagentDrag(super::subagent_float::FloatKey),
    SubagentScrollbar {
        key: super::subagent_float::FloatKey,
        rows: usize,
        columns: usize,
        max: usize,
        offset: usize,
    },
    /// Show a group's subagent cards from this child onward.
    SubagentPage {
        group: u64,
        start: usize,
    },
    /// Give a group of subagent cards the whole pane area, or take it back.
    SubagentExpand(u64),
    /// End a program this window launched; its card closes when it has really exited.
    CancelSubagent(super::subagent_float::FloatKey),
    /// Put away an image preview card (dismiss (pane, id, revision)).
    DismissImagePreview {
        pane: u64,
        id: u64,
        revision: u64,
    },
    /// Switch page within an image preview group for a pane.
    ImagePreviewPage {
        pane: u64,
        page: usize,
    },
    /// An image preview card's body: inert on click and wheel.
    ImagePreviewCard {
        pane: u64,
        id: u64,
    },
    /// A click on an agent-session card (permission answer, prompt, interrupt, stop).
    AgentSession(super::agent_session_float::CardAction),
    OpenController,
    Controller(super::controller::Action),
    OpenLaunch,
    SubmitLaunch,
}

/// A direction for keyboard pane navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub rect: [f32; 4],
    pub action: UiAction,
}

pub fn contains([x, y, w, h]: [f32; 4], (px, py): (f32, f32)) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

/// Interaction state the chrome needs to draw hover and press feedback.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pointer {
    pub pos: Option<(f32, f32)>,
    pub pressed: bool,
}

pub struct Canvas<'a> {
    pub scene: &'a mut Scene,
    pub painter: &'a mut Painter,
    pub theme: &'a Theme,
    pub pointer: Pointer,
    pub zh: bool,
    /// Registered in paint order; the topmost (last) matching hit wins.
    pub hits: Vec<Hit>,
}

/// Button look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Dark metal chrome button.
    Metal,
    /// Text and optional inline icon without a resting fill or border.
    Ghost,
    /// Accent (primary) button, also used for an "on" toggle.
    Accent,
    /// Icon glyph drawn with the symbol face.
    Icon,
    /// An icon toggle that is on: accent fill, symbol face.
    IconOn,
}

pub const UI_SIZE: f32 = 13.0;
pub const SMALL_SIZE: f32 = 12.0;
pub const TINY_SIZE: f32 = 10.0;
/// Starting terminal font size: the preferences default, so a fresh install and a reset
/// (`FontZoom(0)`) agree.
pub const MONO_SIZE: f32 = super::prefs::FONT_DEFAULT;

impl Canvas<'_> {
    /// Pick by language: `t("Cancel", "取消")`.
    pub fn t<'s>(&self, en: &'s str, zh: &'s str) -> &'s str {
        if self.zh { zh } else { en }
    }

    pub fn color(&self, c: ThemeColor) -> Color {
        theme::to_color(c)
    }

    pub fn hovered(&self, rect: [f32; 4]) -> bool {
        self.pointer.pos.is_some_and(|p| contains(rect, p))
    }

    pub fn hit(&mut self, rect: [f32; 4], action: UiAction) {
        self.hits.push(Hit { rect, action });
    }

    pub fn fill(&mut self, rect: [f32; 4], color: ThemeColor, radius: f32) {
        paint::quad(self.scene, rect, theme::to_color(color), radius);
    }

    pub fn panel(&mut self, rect: [f32; 4], fill: ThemeColor, edge: ThemeColor, radius: f32) {
        paint::framed(
            self.scene,
            rect,
            theme::to_color(fill),
            radius,
            (1.0, theme::to_color(edge)),
        );
    }

    /// Text vertically centred in `rect`, starting at its left edge, elided to its width.
    pub fn label(&mut self, rect: [f32; 4], text: &str, spec: TextSpec, color: ThemeColor) -> f32 {
        let m = self.painter.measure(text, spec);
        let y = rect[1] + (rect[3] - m.height) / 2.0;
        self.painter.text_elided(
            self.scene,
            text,
            spec,
            (rect[0], y),
            rect[2],
            theme::to_color(color),
        )
    }

    /// Text centred both ways in `rect`.
    pub fn label_centered(
        &mut self,
        rect: [f32; 4],
        text: &str,
        spec: TextSpec,
        color: ThemeColor,
    ) {
        let m = self.painter.measure(text, spec);
        let x = rect[0] + ((rect[2] - m.width) / 2.0).max(0.0);
        self.label(
            [x, rect[1], rect[2] - (x - rect[0]), rect[3]],
            text,
            spec,
            color,
        );
    }

    /// Natural width of a button showing `text`.
    pub fn button_width(&mut self, text: &str, kind: ButtonKind) -> f32 {
        match kind {
            ButtonKind::Icon | ButtonKind::IconOn => 34.0,
            _ => self.painter.measure(text, TextSpec::ui(UI_SIZE)).width + 24.0,
        }
    }

    /// A clickable button with hover/press feedback.
    pub fn button(&mut self, rect: [f32; 4], text: &str, kind: ButtonKind, action: UiAction) {
        let c = self.theme.colors;
        let hover = self.hovered(rect);
        let pressed = hover && self.pointer.pressed;
        let (fill, fg, edge) = match kind {
            ButtonKind::Accent | ButtonKind::IconOn => (
                if pressed {
                    c.primary_pressed
                } else if hover {
                    c.primary_hover
                } else {
                    c.primary
                },
                c.primary_foreground,
                c.ring,
            ),
            ButtonKind::Metal => (
                if pressed {
                    c.ghost_pressed
                } else if hover {
                    c.ghost_hover
                } else {
                    c.secondary
                },
                c.foreground,
                c.border,
            ),
            ButtonKind::Ghost | ButtonKind::Icon => (
                if pressed {
                    c.ghost_pressed
                } else if hover {
                    c.ghost_hover
                } else {
                    c.surface.with_alpha(0.0)
                },
                c.foreground,
                c.border.with_alpha(if hover { 0.5 } else { 0.0 }),
            ),
        };
        self.panel(rect, fill, edge, self.theme.radii.md.min(rect[3] / 2.0));
        let spec = match kind {
            ButtonKind::Icon | ButtonKind::IconOn => TextSpec {
                face: super::paint::Face::Symbol,
                ..TextSpec::ui(15.0)
            },
            _ => TextSpec::ui(UI_SIZE),
        };
        self.label_centered(rect, text, spec, fg);
        self.hit(rect, action);
    }

    /// Small coloured dot plus state word, e.g. "● working".
    pub fn chip(&mut self, rect: [f32; 4], color: ThemeColor, text: &str) {
        let c = self.theme.colors;
        self.panel(rect, c.muted, color.with_alpha(0.5), rect[3] / 2.0);
        let dot = 6.0;
        self.fill(
            [rect[0] + 8.0, rect[1] + (rect[3] - dot) / 2.0, dot, dot],
            color,
            dot / 2.0,
        );
        self.label(
            [rect[0] + 18.0, rect[1], rect[2] - 24.0, rect[3]],
            text,
            TextSpec::ui(TINY_SIZE + 1.0),
            c.foreground,
        );
    }

    pub fn chip_width(&mut self, text: &str) -> f32 {
        self.painter
            .measure(text, TextSpec::ui(TINY_SIZE + 1.0))
            .width
            + 26.0
    }
}

/// The topmost hit under `point`.
pub fn hit_at(hits: &[Hit], point: (f32, f32)) -> Option<&Hit> {
    hits.iter().rev().find(|h| contains(h.rect, point))
}

#[cfg(test)]
mod tests {
    use super::super::paint::Fonts;
    use super::*;

    #[test]
    fn topmost_hit_wins() {
        let hits = vec![
            Hit {
                rect: [0.0, 0.0, 100.0, 100.0],
                action: UiAction::CloseDialog,
            },
            Hit {
                rect: [10.0, 10.0, 20.0, 20.0],
                action: UiAction::NewTab,
            },
        ];
        assert_eq!(
            hit_at(&hits, (15.0, 15.0)).unwrap().action,
            UiAction::NewTab
        );
        assert_eq!(
            hit_at(&hits, (50.0, 50.0)).unwrap().action,
            UiAction::CloseDialog
        );
        assert!(hit_at(&hits, (150.0, 50.0)).is_none());
        assert!(
            !contains([0.0, 0.0, 10.0, 10.0], (10.0, 5.0)),
            "right edge is exclusive"
        );
    }

    #[test]
    fn button_draws_and_registers_its_hit() {
        let mut scene = Scene::new();
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        let theme = theme::theme();
        let mut canvas = Canvas {
            scene: &mut scene,
            painter: &mut painter,
            theme: &theme,
            pointer: Pointer::default(),
            zh: true,
            hits: Vec::new(),
        };
        let w = canvas.button_width("+ 分頁", ButtonKind::Ghost);
        canvas.button(
            [0.0, 0.0, w, 28.0],
            "+ 分頁",
            ButtonKind::Ghost,
            UiAction::NewTab,
        );
        assert_eq!(canvas.t("Tab", "分頁"), "分頁");
        assert_eq!(canvas.hits.len(), 1);
        assert_eq!(
            hit_at(&canvas.hits, (w / 2.0, 14.0)).unwrap().action,
            UiAction::NewTab
        );
        assert!(scene.commands().len() >= 2, "frame quad and label");
    }
}
