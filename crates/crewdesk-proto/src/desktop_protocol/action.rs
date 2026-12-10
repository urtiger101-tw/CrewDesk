use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridTarget {
    pub daemon_epoch: String,
    pub pane_id: u64,
    pub grid_epoch: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyModifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKey {
    Character(char),
    Enter,
    Tab,
    BackTab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    Function(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    None,
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerKind {
    Press,
    Release,
    Move,
}

/// Configured controls expose display metadata and local semantics, never command text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridControls {
    /// Optional ID of an existing configured forward-attention Core control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attention: Option<String>,
    pub revision: u64,
    pub toolbar_visible: bool,
    pub toolbar_fkeys: bool,
    pub prefix: String,
    pub buttons: Vec<GridControl>,
    pub bindings: Vec<GridBinding>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridControl {
    pub id: String,
    pub key: String,
    pub label: String,
    pub label_zh_tw: String,
    pub action: GridControlAction,
    pub confirmation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridBinding {
    pub key: String,
    pub control: GridControl,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GridControlAction {
    Core,
    ToggleToolbar,
    SetToolbar {
        visible: bool,
    },
    Copy {
        page_up: bool,
    },
    Choose {
        windows_only: bool,
    },
    ToggleSidebar,
    Detach,
    /// GUI-local prompt prefilled with the current name; the result is sent as
    /// [`GridAction::RenameTab`] (window) or [`GridAction::RenameWorkspace`] (session).
    Rename {
        target: RenameTarget,
    },
    /// GUI-local overlay listing the effective bindings already present in
    /// [`GridControls::bindings`]; no daemon round trip.
    ListKeys,
    Unavailable {
        reason: String,
    },
}

/// What a configured rename command renames in the native client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenameTarget {
    /// `rename-window`: the tab that contains the target pane.
    Window,
    /// `rename-session`: the workspace that contains the target pane.
    Session,
}

impl GridControls {
    pub fn validate(&self) -> Result<(), GridError> {
        if self.revision == 0 || self.buttons.len() > 12 || self.bindings.len() > 256 {
            return Err(GridError::LimitExceeded);
        }
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for value in std::iter::once(self.prefix.as_str()).chain(
            self.buttons
                .iter()
                .chain(self.bindings.iter().map(|binding| &binding.control))
                .flat_map(|control| {
                    [
                        control.id.as_str(),
                        control.key.as_str(),
                        control.label.as_str(),
                        control.label_zh_tw.as_str(),
                    ]
                }),
        ) {
            bounded_string(value)?;
            if value.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            }) {
                return Err(GridError::InvalidRequest);
            }
        }
        for control in self
            .buttons
            .iter()
            .chain(self.bindings.iter().map(|binding| &binding.control))
        {
            if !ids.insert(&control.id) {
                return Err(GridError::InvalidRequest);
            }
            if let GridControlAction::Unavailable { reason } = &control.action {
                bounded_string(reason)?;
                if reason.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                }) {
                    return Err(GridError::InvalidRequest);
                }
            }
        }
        for (index, control) in self.buttons.iter().enumerate() {
            if control.key != format!("F{}", index + 1) {
                return Err(GridError::InvalidRequest);
            }
        }
        for binding in &self.bindings {
            if binding.key != binding.control.key || !keys.insert(&binding.key) {
                return Err(GridError::InvalidRequest);
            }
        }
        if let Some(id) = &self.next_attention
            && self
                .control(id)
                .is_none_or(|control| control.action != GridControlAction::Core)
        {
            return Err(GridError::InvalidRequest);
        }
        Ok(())
    }

    pub fn control(&self, id: &str) -> Option<&GridControl> {
        self.buttons
            .iter()
            .chain(self.bindings.iter().map(|binding| &binding.control))
            .find(|control| control.id == id)
    }
}

/// Explicit native actions. The daemon validates stable IDs and known layout
/// names before mutation; this contract accepts no arbitrary command or program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GridAction {
    NewPane {
        pane_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// Registered account name; the daemon derives its environment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    NewTab {
        workspace_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// Registered account name; the daemon derives its environment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    Layout {
        pane_id: u64,
        name: String,
    },
    SetAutoFocus {
        pane_id: u64,
        enabled: bool,
    },
    InvokeControl {
        revision: u64,
        id: String,
        pane_id: u64,
        confirmed: bool,
        input_seq: u64,
    },
    SetCopyBuffer {
        text: String,
    },
    /// Rename a tab by stable ID; `name` must pass [`validate_display_name`].
    RenameTab {
        tab_id: u64,
        name: String,
    },
    /// Rename a workspace by stable ID; `name` must pass [`validate_display_name`].
    RenameWorkspace {
        workspace_id: u64,
        name: String,
    },
    /// Close one pane of the viewer's workspace by stable ID. Closing kills the
    /// pane's process, so the daemon refuses it unless the user confirmed.
    ClosePane {
        pane_id: u64,
        confirmed: bool,
    },
    /// Close one tab of the viewer's workspace by stable ID and kill its panes. Like
    /// `ClosePane`, the daemon refuses it unless the user confirmed.
    CloseTab {
        tab_id: u64,
        confirmed: bool,
    },
    /// Set the boundary of the common split of two ordered panes (left/top first).
    /// `position` is an absolute layout-cell coordinate, not an accumulated delta;
    /// `None` restores the split's ratio to 0.5. The daemon validates both IDs,
    /// the axis, tab/workspace scope, finite coordinates and minimum sizes.
    ResizePane {
        tab_id: u64,
        pane_id: u64,
        other_pane_id: u64,
        dir: crate::layout::Dir,
        position: Option<f32>,
    },
    /// Swap two panes of the same tab (move a pane to another pane's slot). PTYs,
    /// buffers and agent identities move with their pane.
    SwapPanes {
        pane_id: u64,
        other_pane_id: u64,
    },
}
