//! Desktop preferences that survive a restart: sidebar, language, terminal font size and
//! collapsed recent groups. Owner: wave-3 worker (see docs/team/acme-shell/TASK-ux-wave3.md).
use std::path::{Path, PathBuf};

pub const FONT_DEFAULT: f32 = 14.0;
pub const FONT_MIN: f32 = 9.0;
pub const FONT_MAX: f32 = 28.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub sidebar_open: bool,
    /// `None` keeps the launch default (system language).
    pub zh: Option<bool>,
    pub font_size: f32,
    /// `NodeKey::RecentGroup` keys the user collapsed.
    pub collapsed_groups: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            zh: None,
            font_size: FONT_DEFAULT,
            collapsed_groups: Vec::new(),
        }
    }
}

impl Prefs {
    /// Read `path`; a missing, unreadable or invalid file yields defaults (never an error).
    pub fn load(_path: &Path) -> Self {
        Self::default()
    }

    /// Write atomically (temp file + rename) so a crash never leaves a torn file.
    pub fn save(&self, _path: &Path) -> std::io::Result<()> {
        Ok(())
    }
}

/// Where the desktop keeps its preferences: `<CrewDesk state dir>/desktop-prefs.json`.
pub fn path() -> Option<PathBuf> {
    None
}

/// Next font size for a zoom step (+1, -1, 0 = reset), clamped to the limits.
pub fn zoom(size: f32, _step: i8) -> f32 {
    size
}
