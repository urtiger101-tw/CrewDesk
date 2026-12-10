//! Desktop preferences that survive a restart: sidebar, language, terminal font size and
//! collapsed recent groups. Owner: wave-3 worker (see docs/team/acme-shell/TASK-ux-wave3.md).
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::model::SidebarMode;
use super::paste::PasteOverride;

/// Terminal font size in points. Also the painter's starting size (`canvas::MONO_SIZE`).
pub const FONT_DEFAULT: f32 = 16.0;
/// The default before preferences were versioned; see [`migrate`].
const FONT_DEFAULT_V0: f32 = 14.0;
/// Version written with every save. Files without a `version` field are version 0.
pub const PREFS_VERSION: u32 = 1;
pub const FONT_MIN: f32 = 9.0;
pub const FONT_MAX: f32 = 28.0;

const FILE_NAME: &str = "desktop-prefs.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Format version ([`PREFS_VERSION`] once loaded or saved; 0 for an unversioned file).
    #[serde(deserialize_with = "version_from_json")]
    pub version: u32,
    /// Legacy flag, still written (`false` only for `Hidden`) so an older build can read the
    /// file. On load it only matters when `sidebar_mode` is absent.
    pub sidebar_open: bool,
    #[serde(deserialize_with = "mode_from_json")]
    pub sidebar_mode: SidebarMode,
    /// Snap (magnetic) pane mode; on unless the user turned it off.
    pub snap: bool,
    /// `None` keeps the launch default (system language).
    pub zh: Option<bool>,
    #[serde(deserialize_with = "font_from_json")]
    pub font_size: f32,
    /// `NodeKey::RecentGroup` keys the user collapsed.
    pub collapsed_groups: Vec<String>,
    /// Config-only per-agent image/file paste overrides; missing entries use the profile.
    pub paste_overrides: BTreeMap<String, PasteOverride>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            version: PREFS_VERSION,
            sidebar_open: true,
            sidebar_mode: SidebarMode::Expanded,
            snap: true,
            zh: None,
            font_size: FONT_DEFAULT,
            collapsed_groups: Vec::new(),
            paste_overrides: BTreeMap::new(),
        }
    }
}

/// Accept any JSON value for the font size: a number is kept as is (clamped later), anything
/// else (`null`, a string, an object) becomes the default so one bad field cannot discard the
/// rest of the file.
fn font_from_json<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_f64().map_or(FONT_DEFAULT, |size| size as f32))
}

/// Any JSON value is accepted; anything but a whole number reads as 0 (unversioned).
fn version_from_json<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(version_of(&value))
}

fn version_of(value: &serde_json::Value) -> u32 {
    value
        .as_u64()
        .map_or(0, |v| u32::try_from(v).unwrap_or(u32::MAX))
}

/// Any JSON value is accepted; an unknown name or type means `Expanded`.
fn mode_from_json<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SidebarMode, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_str()
        .map_or(SidebarMode::Expanded, SidebarMode::from_name))
}

/// Clamp a font size into `[FONT_MIN, FONT_MAX]`; a non-finite size becomes the default.
fn clamp_font(size: f32) -> f32 {
    if size.is_finite() {
        size.round().clamp(FONT_MIN, FONT_MAX)
    } else {
        FONT_DEFAULT
    }
}

impl Prefs {
    /// Read `path`; a missing, unreadable or invalid file yields defaults (never an error).
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return Self::default();
        };
        let has_mode = value.get("sidebar_mode").is_some();
        // A missing or non-numeric version is the unversioned (v0) format.
        let version = value.get("version").map_or(0, version_of);
        let Ok(mut prefs) = serde_json::from_value::<Self>(value) else {
            return Self::default();
        };
        if !has_mode && !prefs.sidebar_open {
            prefs.sidebar_mode = SidebarMode::Hidden;
        }
        prefs.version = version;
        prefs.migrated().sanitized()
    }

    /// Bring an older file up to [`PREFS_VERSION`]. v0 saved the font size whether or not
    /// the user chose it, so a v0 size equal to the old default (14) is taken as "never
    /// changed" and moves to the new default; any other size is the user's and is kept.
    fn migrated(mut self) -> Self {
        if self.version == 0 && self.font_size.to_bits() == FONT_DEFAULT_V0.to_bits() {
            self.font_size = FONT_DEFAULT;
        }
        self.version = PREFS_VERSION;
        self
    }

    /// Write atomically (temp file + rename) so a crash never leaves a torn file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(&self.clone().sanitized())
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let temp = temp_path(path);
        let written = write_synced(&temp, &bytes).and_then(|()| std::fs::rename(&temp, path));
        if written.is_err() {
            // Best effort: the original error is what the caller needs, not a cleanup failure.
            let _ = std::fs::remove_file(&temp);
        }
        written
    }

    /// Enforce the value limits on data read from disk or about to be written.
    fn sanitized(mut self) -> Self {
        self.font_size = clamp_font(self.font_size);
        self.version = PREFS_VERSION;
        self.sidebar_open = self.sidebar_mode != SidebarMode::Hidden;
        self
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Where the desktop keeps its preferences: `<CrewDesk home>/desktop-prefs.json`.
/// `RuntimePaths::state` names a state *file*, so the preferences live beside it under `home`.
pub fn path() -> Option<PathBuf> {
    crate::brand::paths()
        .ok()
        .map(|paths| paths.home.join(FILE_NAME))
}

/// Next font size for a zoom step (+1, -1, 0 = reset), clamped to the limits.
pub fn zoom(size: f32, step: i8) -> f32 {
    match step {
        0 => FONT_DEFAULT,
        _ => clamp_font(size + f32::from(step.signum())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Unique scratch directory under the system temp dir, removed on drop (also on panic).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let unique = format!(
                "crewdesk-prefs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let dir = std::env::temp_dir().join(unique);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create prefs test dir");
            Self(dir)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, text: &str) {
        std::fs::write(path, text).expect("write prefs test file");
    }

    #[test]
    fn round_trip_keeps_every_field_and_creates_parent_dir() {
        let dir = TempDir::new();
        let path = dir.file("nested/deeper/desktop-prefs.json");
        let saved = Prefs {
            version: PREFS_VERSION,
            sidebar_open: true,
            sidebar_mode: SidebarMode::Rail,
            snap: false,
            zh: Some(true),
            font_size: 17.0,
            collapsed_groups: vec!["recent:alpha".into(), "recent:beta".into()],
            paste_overrides: BTreeMap::from([
                ("claude".into(), PasteOverride::Path),
                ("codex".into(), PasteOverride::Raw),
            ]),
        };
        saved.save(&path).expect("save creates parent dirs");
        assert_eq!(Prefs::load(&path), saved);
        assert!(!temp_path(&path).exists(), "temp file must be renamed away");
    }

    #[test]
    fn missing_file_yields_defaults() {
        let dir = TempDir::new();
        assert_eq!(Prefs::load(&dir.file("absent.json")), Prefs::default());
    }

    #[test]
    fn config_paste_overrides_survive_unrelated_preference_saves() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        write(
            &path,
            r#"{"paste_overrides":{"claude":"path","codex":"raw"}}"#,
        );
        let loaded = Prefs::load(&path);
        assert_eq!(
            loaded.paste_overrides,
            BTreeMap::from([
                ("claude".into(), PasteOverride::Path),
                ("codex".into(), PasteOverride::Raw),
            ])
        );
        let changed = Prefs {
            sidebar_open: false,
            sidebar_mode: SidebarMode::Hidden,
            snap: false,
            zh: Some(true),
            font_size: 20.0,
            collapsed_groups: vec!["recent:one".into()],
            ..loaded
        };
        changed.save(&path).expect("save unrelated preferences");
        assert_eq!(Prefs::load(&path), changed);
    }

    #[test]
    fn corrupt_or_wrong_shape_file_yields_defaults() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        for text in ["{not json", "[1, 2, 3]", "", "\"just a string\""] {
            write(&path, text);
            assert_eq!(Prefs::load(&path), Prefs::default(), "input {text:?}");
        }
    }

    #[test]
    fn font_size_is_clamped_on_load() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        write(&path, r#"{"font_size": 100.0}"#);
        assert_eq!(Prefs::load(&path).font_size, FONT_MAX);
        write(&path, r#"{"font_size": 1.0}"#);
        assert_eq!(Prefs::load(&path).font_size, FONT_MIN);
        write(&path, r#"{"font_size": 16.0}"#);
        assert_eq!(Prefs::load(&path).font_size, 16.0);
    }

    #[test]
    fn non_finite_or_non_numeric_font_size_falls_back_without_losing_other_fields() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        for text in [
            r#"{"font_size": null, "zh": true}"#,
            r#"{"font_size": "huge", "zh": true}"#,
            r#"{"font_size": {"px": 20}, "zh": true}"#,
        ] {
            write(&path, text);
            let loaded = Prefs::load(&path);
            assert_eq!(loaded.font_size, FONT_DEFAULT, "input {text}");
            assert_eq!(loaded.zh, Some(true), "input {text}");
        }
    }

    #[test]
    fn save_never_writes_a_non_finite_or_out_of_range_font_size() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        let nan = Prefs {
            font_size: f32::NAN,
            ..Prefs::default()
        };
        nan.save(&path).unwrap();
        assert_eq!(Prefs::load(&path).font_size, FONT_DEFAULT);
        Prefs {
            font_size: 99.0,
            ..Prefs::default()
        }
        .save(&path)
        .unwrap();
        assert_eq!(Prefs::load(&path).font_size, FONT_MAX);
    }

    #[test]
    fn partial_json_fills_missing_fields_with_defaults() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        write(&path, r#"{"zh": false}"#);
        assert_eq!(
            Prefs::load(&path),
            Prefs {
                zh: Some(false),
                ..Prefs::default()
            }
        );
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        write(
            &path,
            r#"{"sidebar_open": false, "future_flag": [1, 2], "theme": {"x": 1}, "font_size": 15}"#,
        );
        let loaded = Prefs::load(&path);
        assert_eq!(loaded.sidebar_mode, SidebarMode::Hidden);
        assert_eq!(loaded.font_size, 15.0);
    }

    #[test]
    fn sidebar_mode_back_compat_and_unknown_values() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        for (text, want) in [
            (r#"{"sidebar_open": false}"#, SidebarMode::Hidden),
            (r#"{"sidebar_open": true}"#, SidebarMode::Expanded),
            (r#"{}"#, SidebarMode::Expanded),
            (r#"{"sidebar_mode": "rail"}"#, SidebarMode::Rail),
            (
                r#"{"sidebar_mode": "hidden", "sidebar_open": true}"#,
                SidebarMode::Hidden,
            ),
            (
                r#"{"sidebar_mode": "rail", "sidebar_open": false}"#,
                SidebarMode::Rail,
            ),
            (r#"{"sidebar_mode": "wide"}"#, SidebarMode::Expanded),
            (
                r#"{"sidebar_mode": 3, "sidebar_open": false}"#,
                SidebarMode::Expanded,
            ),
            (r#"{"sidebar_mode": null}"#, SidebarMode::Expanded),
        ] {
            write(&path, text);
            assert_eq!(Prefs::load(&path).sidebar_mode, want, "input {text}");
        }
    }

    #[test]
    fn save_writes_mode_and_legacy_flag() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        for (mode, name, open) in [
            (SidebarMode::Expanded, "expanded", true),
            (SidebarMode::Rail, "rail", true),
            (SidebarMode::Hidden, "hidden", false),
        ] {
            Prefs {
                sidebar_mode: mode,
                ..Prefs::default()
            }
            .save(&path)
            .unwrap();
            let json: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(json["sidebar_mode"], name);
            assert_eq!(json["sidebar_open"], open);
            assert_eq!(Prefs::load(&path).sidebar_mode, mode);
        }
    }

    #[test]
    fn save_replaces_existing_file_and_failure_is_reported() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        Prefs::default().save(&path).unwrap();
        let second = Prefs {
            zh: Some(true),
            ..Prefs::default()
        };
        second.save(&path).unwrap();
        assert_eq!(Prefs::load(&path), second);

        let blocker = dir.file("blocker");
        write(&blocker, "a file, not a directory");
        assert!(Prefs::default().save(&blocker.join("child.json")).is_err());
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Migration updates only the legacy default. A current user choice
        /// stays at its bounded whole point size (4f35432, 3dc4c53).
        #[test]
        fn prop_desktop_preferences_migrate_only_the_legacy_default(
            whole in 8u16..29,
            fraction in 0u16..4,
            version in 0u32..4,
        ) {
            let font_size = f32::from(whole) + f32::from(fraction) / 4.0;
            let prefs = Prefs { version, font_size, ..Prefs::default() }.migrated().sanitized();
            let expected = if version == 0 && font_size == 14.0 {
                16.0
            } else {
                font_size.round().clamp(9.0, 28.0)
            };
            prop_assert_eq!(prefs.font_size, expected);
            prop_assert_eq!(prefs.version, PREFS_VERSION);
        }
    }

    #[test]
    fn unversioned_old_default_font_size_moves_to_the_new_default() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        write(&path, r#"{"font_size": 14.0, "zh": true, "snap": false}"#);
        let loaded = Prefs::load(&path);
        assert_eq!(loaded.font_size, FONT_DEFAULT);
        assert_eq!(loaded.version, PREFS_VERSION);
        assert_eq!(
            (loaded.zh, loaded.snap),
            (Some(true), false),
            "other fields kept"
        );
        // Saved back, the file is versioned and the migration never runs again.
        loaded.save(&path).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["version"], PREFS_VERSION);
        assert_eq!(Prefs::load(&path), loaded);
    }

    #[test]
    fn migration_keeps_sizes_the_user_chose() {
        let dir = TempDir::new();
        let path = dir.file("desktop-prefs.json");
        // Unversioned, but not the old default: the user's own size.
        for (text, want) in [
            (r#"{"font_size": 13.0}"#, 13.0),
            (r#"{"font_size": 15}"#, 15.0),
            (r#"{"font_size": 14.4}"#, 14.0),
            (r#"{"font_size": 18.0}"#, 18.0),
        ] {
            write(&path, text);
            assert_eq!(Prefs::load(&path).font_size, want, "input {text}");
        }
        // Versioned: 14 is a size the user picked after the default changed.
        write(&path, r#"{"version": 1, "font_size": 14.0}"#);
        assert_eq!(Prefs::load(&path).font_size, 14.0);
        write(&path, r#"{"version": 7, "font_size": 14.0}"#);
        assert_eq!(
            Prefs::load(&path).font_size,
            14.0,
            "a newer file is not migrated"
        );
        // A bad version field reads as unversioned without losing the file.
        write(&path, r#"{"version": "x", "font_size": 14.0, "zh": false}"#);
        let loaded = Prefs::load(&path);
        assert_eq!((loaded.font_size, loaded.zh), (FONT_DEFAULT, Some(false)));
    }

    #[test]
    fn zoom_steps_and_reset() {
        assert_eq!(zoom(14.0, 1), 15.0);
        assert_eq!(zoom(14.0, -1), 13.0);
        assert_eq!(zoom(FONT_MAX, 1), FONT_MAX);
        assert_eq!(zoom(FONT_MIN, -1), FONT_MIN);
        assert_eq!(zoom(20.0, 0), FONT_DEFAULT);
        assert_eq!(zoom(f32::NAN, 1), FONT_DEFAULT);
    }

    #[test]
    fn path_names_the_prefs_file() {
        if let Some(path) = path() {
            assert_eq!(path.file_name(), Some(std::ffi::OsStr::new(FILE_NAME)));
        }
    }
}
