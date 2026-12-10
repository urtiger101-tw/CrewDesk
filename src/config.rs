use crate::commands::{DEFAULT_BINDINGS, key_name, normalize_key, parse};
use crossterm::event::KeyEvent;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

/// Most toolbar buttons (one per function key, F1..F12).
pub const TOOLBAR_MAX_BUTTONS: usize = 12;
/// Widest toolbar label, in display columns.
const TOOLBAR_LABEL_MAX: usize = 24;

/// Placement side of the sidebar in the TUI / GUI layout.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
#[derive(Default)]
pub enum SidebarSide {
    #[serde(alias = "LEFT", alias = "Left")]
    Left,
    #[serde(alias = "RIGHT", alias = "Right")]
    #[default]
    Right,
}

impl SidebarSide {
    #[inline]
    pub const fn is_left(&self) -> bool {
        matches!(self, SidebarSide::Left)
    }

    #[inline]
    pub const fn is_right(&self) -> bool {
        matches!(self, SidebarSide::Right)
    }
}

impl std::str::FromStr for SidebarSide {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Ok(SidebarSide::Left),
            "right" => Ok(SidebarSide::Right),
            other => Err(format!("sidebar-side: expected left|right, got {other}")),
        }
    }
}

impl std::fmt::Display for SidebarSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SidebarSide::Left => write!(f, "left"),
            SidebarSide::Right => write!(f, "right"),
        }
    }
}

/// One `[[toolbar_buttons]]` entry: the label drawn after its F-key chip and the command line
/// a click (or the F-key) runs.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToolbarButton {
    pub label: String,
    pub command: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct Config {
    #[serde(alias = "auto-focus")]
    pub auto_focus: crate::server::autofocus::Mode,
    #[serde(alias = "auto-focus-scope")]
    pub auto_focus_scope: crate::server::autofocus::Scope,
    #[serde(alias = "auto-focus-idle-ms")]
    pub auto_focus_idle_ms: u64,
    #[serde(alias = "auto-focus-dwell-ms")]
    pub auto_focus_dwell_ms: u64,
    /// Prefix key, e.g. "C-b", "C-a"
    pub prefix: String,
    /// Shell to launch in new panes (default: $SHELL / powershell)
    pub shell: Option<String>,
    /// Set new Windows pane console code pages to UTF-8.
    pub pane_utf8: bool,
    pub scrollback: usize,
    pub mouse: bool,
    /// Show herdr-like sidebar with pane/agent status
    pub sidebar: bool,
    /// Placement side of the sidebar: left (default in CrewDesk) | right (Crew compatibility)
    #[serde(alias = "sidebar-side")]
    pub sidebar_side: SidebarSide,
    pub sidebar_width: u16,
    /// Optional left workspace tree; separate from the legacy right agents sidebar.
    pub workspace_tree: bool,
    /// Lower the contrast of inactive Aurora pane chrome, never child output.
    pub dim_inactive: bool,
    /// Optional read-only changed-files panel in Aurora.
    pub changed_files: bool,
    pub changed_files_width: u16,
    /// Seconds after last output during which a pane is considered "busy"
    pub busy_secs: f32,
    /// Name windows after the foreground process (unless renamed manually)
    pub automatic_rename: bool,
    /// Copy selections to the system clipboard via OSC 52
    pub osc52: bool,
    /// Extra key bindings (after the prefix): key -> command
    pub bind: BTreeMap<String, String>,
    /// Keys to remove from the default bindings ("all" removes every default)
    pub unbind: Vec<String>,
    /// Commands run after the config is loaded
    pub commands: Vec<String>,
    /// Save the layout to a state file and restore it when the server restarts
    pub persist: bool,
    /// Show key hints (status-bar help, which-key bar, first-attach tip)
    pub hints: bool,
    /// Ask y/n before interactive kill-pane / kill-window / chooser kill
    pub confirm_close: bool,
    /// Pane title rows: off | auto | always
    pub pane_titles: String,
    /// Literal display templates; $name / ${name} substitute metadata or built-in fields.
    pub pane_template: String,
    pub sidebar_pane_template: String,
    /// Optional single-line pane label segments; empty values use the legacy template.
    pub sidebar_pane_segments: Vec<crate::metadata::display::SidebarSegment>,
    pub sidebar_workspace_template: String,
    /// Infer kind from live pane processes, without claiming a semantic lifecycle authority.
    pub agent_detection: bool,
    /// Infer confirmation prompts on quiet detected-agent panes without an explicit report.
    #[serde(alias = "attention-heuristic")]
    pub attention_heuristic: bool,
    /// Minimum quiet milliseconds before the prompt heuristic classifies a pane (clamped to >= busy_secs).
    #[serde(alias = "attention-quiet-ms")]
    pub attention_quiet_ms: u64,
    /// Show image links that appear on a pane's screen in its image card: all (URLs and local
    /// paths, default) | local (local paths only, no network) | off.
    #[serde(alias = "image-links")]
    pub image_links: crate::image_preview::ImageLinks,
    /// Sensitive-command guard on API shell input: block (default) | off.
    #[serde(alias = "guard-commands")]
    pub guard_commands: crate::guard::CommandPolicy,
    /// Colors and glyphs (`[theme]` table)
    pub theme: crate::theme::ThemeCfg,
    /// UI language: auto (from each client's locale) | en | zh-TW
    pub lang: String,
    /// Show the function-key toolbar and divider (needs at least 5 rows)
    pub toolbar: bool,
    /// F2..F12 trigger toolbar buttons directly; F1 always toggles the toolbar
    pub toolbar_fkeys: bool,
    /// Shift+Up/Down and Shift+PageUp/PageDown scroll the active pane's earlier output
    pub scroll_keys: bool,
    /// Custom toolbar buttons in F-key order (at most 12); empty = the default buttons
    pub toolbar_buttons: Vec<ToolbarButton>,
    #[serde(default)]
    pub profiles: Vec<crate::profile::AgentProfile>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            auto_focus: crate::server::autofocus::Mode::Off,
            auto_focus_scope: crate::server::autofocus::Scope::Session,
            auto_focus_idle_ms: 2500,
            auto_focus_dwell_ms: 4000,
            prefix: "C-b".into(),
            shell: None,
            pane_utf8: true,
            scrollback: 10000,
            mouse: true,
            sidebar: false,
            sidebar_side: SidebarSide::Right,
            sidebar_width: 28,
            workspace_tree: false,
            dim_inactive: false,
            changed_files: false,
            changed_files_width: 28,
            busy_secs: 1.5,
            automatic_rename: true,
            osc52: true,
            bind: BTreeMap::new(),
            unbind: vec![],
            commands: vec![],
            persist: true,
            hints: true,
            confirm_close: true,
            pane_titles: "always".into(),
            pane_template: String::new(),
            sidebar_pane_template: String::new(),
            sidebar_pane_segments: Vec::new(),
            sidebar_workspace_template: String::new(),
            agent_detection: true,
            attention_heuristic: true,
            attention_quiet_ms: 3000,
            image_links: crate::image_preview::ImageLinks::All,
            guard_commands: crate::guard::CommandPolicy::Block,
            theme: crate::theme::ThemeCfg::default(),
            lang: "auto".into(),
            toolbar: true,
            toolbar_fkeys: false,
            scroll_keys: true,
            toolbar_buttons: Vec::new(),
            profiles: Vec::new(),
        }
    }
}

/// Initialize only the new desktop profile; an existing user configuration wins.
#[cfg(any(feature = "desktop", test))]
pub(crate) fn ensure_desktop_profile(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => file.write_all(b"# CrewDesk desktop profile\nsidebar_side = 'left'\n"),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn config_path() -> Result<PathBuf, crate::api::ApiError> {
    Ok(crate::brand::paths()?.config.clone())
}

/// Control, bidi formatting, directional mark, line/paragraph separator, BOM and interlinear
/// annotation characters; never allowed in a label.
fn unsafe_label_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200e}'
                | '\u{200f}'
                | '\u{061c}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
        )
}

/// Check `[[toolbar_buttons]]`: at most [`TOOLBAR_MAX_BUTTONS`], every command parses, every
/// label is non-blank, at most `TOOLBAR_LABEL_MAX` columns and has no control or bidi
/// characters.
pub fn validate_toolbar(buttons: &[ToolbarButton]) -> Result<(), String> {
    if buttons.len() > TOOLBAR_MAX_BUTTONS {
        return Err(format!(
            "toolbar_buttons: at most {TOOLBAR_MAX_BUTTONS} buttons (F1..F12), got {}",
            buttons.len()
        ));
    }
    for (i, b) in buttons.iter().enumerate() {
        let n = i + 1;
        let label = &b.label;
        // width 0 catches labels made only of zero-width characters, which `trim` keeps
        if label.trim().is_empty()
            || label.chars().any(unsafe_label_char)
            || !(1..=TOOLBAR_LABEL_MAX).contains(&label.width())
        {
            return Err(format!(
                "toolbar_buttons F{n}: label must be 1-{TOOLBAR_LABEL_MAX} columns without control or bidi characters"
            ));
        }
        parse(&b.command).map_err(|e| format!("toolbar_buttons F{n}: command: {e}"))?;
    }
    Ok(())
}

fn parse_bool(v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        _ => Err(format!("expected on/off, got {v}")),
    }
}

impl Config {
    pub fn load() -> Result<Config, crate::api::ApiError> {
        let path = config_path()?;
        Ok(if path.exists() {
            Config::load_from(&path).unwrap_or_else(|e| {
                eprintln!("crewdesk-hub: {e}");
                Config::default()
            })
        } else {
            Config::default()
        })
    }

    pub fn load_from(p: &std::path::Path) -> Result<Config, String> {
        let s = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let config: Config = toml::from_str(&s)
            .map_err(|_| "config error: invalid TOML or configuration value".to_string())?;
        for template in [
            &config.pane_template,
            &config.sidebar_pane_template,
            &config.sidebar_workspace_template,
        ] {
            crate::metadata::display::validate_template(template)?;
        }
        crate::metadata::display::validate_segments(&config.sidebar_pane_segments)?;
        validate_toolbar(&config.toolbar_buttons)?;
        crate::profile::validate_all(&config.profiles).map_err(|e| e.message)?;
        Ok(config)
    }

    pub fn default_shell(&self) -> String {
        if let Some(s) = &self.shell {
            return s.clone();
        }
        if cfg!(windows) {
            windows_default_shell().into()
        } else {
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
        }
    }

    pub fn prefix_name(&self) -> String {
        normalize_key(&self.prefix).unwrap_or_else(|_| "C-b".into())
    }

    pub fn is_prefix(&self, k: &KeyEvent) -> bool {
        key_name(k).is_some_and(|n| n == self.prefix_name())
    }

    /// Build the effective key table: defaults - unbind + bind.
    pub fn bindings(&self) -> (BTreeMap<String, String>, Vec<String>) {
        let mut errs = vec![];
        let mut m: BTreeMap<String, String> = BTreeMap::new();
        if !self.unbind.iter().any(|u| u == "all") {
            for (k, c) in DEFAULT_BINDINGS {
                m.insert(k.to_string(), c.to_string());
            }
            if self.theme.preset == "aurora" {
                m.insert("n".into(), "next-attention".into());
                m.insert("N".into(), "next-window".into());
                m.insert("b".into(), "toggle-workspace-tree".into());
                m.insert("B".into(), "toggle-sidebar".into());
            }
        }
        for u in &self.unbind {
            if let Ok(k) = normalize_key(u) {
                m.remove(&k);
            }
        }
        for (k, c) in &self.bind {
            match (normalize_key(k), parse(c)) {
                (Ok(k), Ok(_)) => {
                    m.insert(k, c.clone());
                }
                (Err(e), _) | (_, Err(e)) => errs.push(format!("bind {k}: {e}")),
            }
        }
        (m, errs)
    }

    /// `set OPTION VALUE`
    pub fn set(&mut self, key: &str, val: &str) -> Result<(), String> {
        let num = |v: &str| {
            v.parse::<f64>()
                .map_err(|_| format!("expected number, got {v}"))
                .and_then(|n| {
                    if n.is_finite() {
                        Ok(n)
                    } else {
                        Err(format!("expected a finite number, got {v}"))
                    }
                })
        };
        match key.replace('_', "-").as_str() {
            "auto-focus" => {
                self.auto_focus = match val {
                    "off" => crate::server::autofocus::Mode::Off,
                    "blocked" => crate::server::autofocus::Mode::Blocked,
                    "on" => crate::server::autofocus::Mode::On,
                    _ => return Err("auto-focus: expected off|blocked|on".into()),
                }
            }
            "auto-focus-scope" => {
                self.auto_focus_scope = match val {
                    "window" => crate::server::autofocus::Scope::Window,
                    "session" => crate::server::autofocus::Scope::Session,
                    "all" => crate::server::autofocus::Scope::All,
                    _ => return Err("auto-focus-scope: expected window|session|all".into()),
                }
            }
            "auto-focus-idle-ms" => {
                self.auto_focus_idle_ms = val
                    .parse()
                    .map_err(|_| "auto-focus-idle-ms: expected milliseconds")?
            }
            "auto-focus-dwell-ms" => {
                self.auto_focus_dwell_ms = val
                    .parse()
                    .map_err(|_| "auto-focus-dwell-ms: expected milliseconds")?
            }
            "prefix" => {
                normalize_key(val)?;
                self.prefix = val.to_string()
            }
            "shell" | "default-shell" | "default-command" => self.shell = Some(val.to_string()),
            "pane-utf8" => self.pane_utf8 = parse_bool(val)?,
            "mouse" => self.mouse = parse_bool(val)?,
            "sidebar" => self.sidebar = parse_bool(val)?,
            "sidebar-side" => {
                self.sidebar_side = val.parse()?;
            }
            "workspace-tree" => self.workspace_tree = parse_bool(val)?,
            "sidebar-width" => self.sidebar_width = num(val)?.clamp(10.0, 100.0) as u16,
            "dim-inactive" => self.dim_inactive = parse_bool(val)?,
            "changed-files" => self.changed_files = parse_bool(val)?,
            "changed-files-width" => self.changed_files_width = num(val)?.clamp(16.0, 60.0) as u16,
            "agent-detection" => self.agent_detection = parse_bool(val)?,
            "attention-heuristic" => self.attention_heuristic = parse_bool(val)?,
            "attention-quiet-ms" => {
                self.attention_quiet_ms = val
                    .parse()
                    .map_err(|_| "attention-quiet-ms: expected milliseconds")?
            }
            "image-links" => self.image_links = val.parse()?,
            "guard-commands" => {
                self.guard_commands = match val.trim().to_ascii_lowercase().as_str() {
                    "block" => crate::guard::CommandPolicy::Block,
                    "off" => crate::guard::CommandPolicy::Off,
                    _ => return Err(format!("guard-commands: expected block|off, got {val}")),
                }
            }
            "pane-template" | "sidebar-pane-template" | "sidebar-workspace-template" => {
                crate::metadata::display::validate_template(val)?;
                match key.replace('_', "-").as_str() {
                    "pane-template" => self.pane_template = val.to_string(),
                    "sidebar-pane-template" => self.sidebar_pane_template = val.to_string(),
                    _ => self.sidebar_workspace_template = val.to_string(),
                }
            }
            "scrollback" | "history-limit" => self.scrollback = num(val)? as usize,
            "busy-secs" => self.busy_secs = num(val)? as f32,
            "automatic-rename" => self.automatic_rename = parse_bool(val)?,
            "osc52" | "set-clipboard" => self.osc52 = parse_bool(val)?,
            "persist" => self.persist = parse_bool(val)?,
            "hints" => self.hints = parse_bool(val)?,
            "lang" | "language" => match val {
                "auto" => self.lang = "auto".into(),
                v => match crate::i18n::Lang::from_locale(v) {
                    Some(l) => self.lang = l.code().into(),
                    None => return Err(format!("lang: expected auto|en|zh-TW, got {v}")),
                },
            },
            "confirm-close" => self.confirm_close = parse_bool(val)?,
            "toolbar" => {
                self.toolbar = parse_bool(val)?;
            }
            "toolbar-fkeys" => self.toolbar_fkeys = parse_bool(val)?,
            "scroll-keys" => self.scroll_keys = parse_bool(val)?,
            "pane-titles" => match val {
                "off" | "auto" | "always" => self.pane_titles = val.to_string(),
                _ => return Err(format!("pane-titles: expected off|auto|always, got {val}")),
            },
            "theme" | "theme-preset" => match val {
                "studio" | "aurora" | "terminal" | "dark" | "light" | "mono" => {
                    self.theme.preset = val.to_string();
                }
                _ => {
                    return Err(format!(
                        "theme: expected studio|aurora|terminal|dark|light|mono, got {val}"
                    ));
                }
            },
            "ascii-glyphs" => match val {
                "auto" | "true" | "false" | "on" | "off" => {
                    self.theme.ascii_glyphs = val.to_string()
                }
                _ => return Err(format!("ascii-glyphs: expected auto|on|off, got {val}")),
            },
            other => return Err(format!("unknown option: {other}")),
        }
        Ok(())
    }
}

const WINDOWS_POWERSHELL: &str = "powershell.exe -NoLogo";
const POWERSHELL_7: &str = "pwsh -NoLogo";

/// Prefer PowerShell 7 when it is installed. Windows PowerShell 5.1 counts each CJK character
/// as one cell whenever the console output code page is UTF-8 (which UTF-8 panes set), so the
/// table rows it pads to the pane width overflow by the extra cells and wrap into blank rows
/// (`ls` in a folder with 下午 timestamps). PowerShell 7 measures them as two cells.
fn windows_default_shell() -> &'static str {
    static SHELL: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    SHELL.get_or_init(|| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        pick_windows_shell(!crate::doctor::find_on_path("pwsh", &path, None).is_empty())
    })
}

fn pick_windows_shell(has_pwsh: bool) -> &'static str {
    if has_pwsh {
        POWERSHELL_7
    } else {
        WINDOWS_POWERSHELL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// An overflowing numeric option is an error without a partial config update (fd2afb0).
        #[test]
        fn prop_config_rejects_overflow_without_mutation(
            strike in 400u16..2000,
            mantissa in 1u16..9999,
            negative in any::<bool>(),
            key in prop::sample::select(vec!["scrollback", "busy-secs", "sidebar-width"]),
        ) {
            let mut config = Config::default();
            let before = (config.scrollback, config.busy_secs, config.sidebar_width);
            let sign = if negative { "-" } else { "" };
            let err = config.set(key, &format!("{sign}{mantissa}e{strike}")).unwrap_err();
            prop_assert!(err.contains("finite"));
            prop_assert_eq!((config.scrollback, config.busy_secs, config.sidebar_width), before);
        }

        /// Choosing a Windows default must not replace a user-configured shell (207fef3, 1d38142).
        #[test]
        fn prop_config_preserves_configured_shell_argv(program in "[a-z]{1,20}", profile in "[a-z]{1,20}") {
            let shell = format!(r#"C:\Tools\{program}.exe -Profile "{profile} work""#);
            let config = Config { shell: Some(shell.clone()), ..Config::default() };
            prop_assert_eq!(config.default_shell(), shell);
        }
    }

    fn load_text(text: &str) -> Result<Config, String> {
        use std::io::Write;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "crew-sidebar-config-{}-{stamp}.toml",
            std::process::id()
        ));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
        drop(file);
        let result = Config::load_from(&path);
        std::fs::remove_file(path).unwrap();
        result
    }

    #[test]
    #[cfg(windows)]
    fn default_shell_suppresses_powershell_banner() {
        let shell = Config::default().default_shell();
        assert!(
            shell == "powershell.exe -NoLogo" || shell == "pwsh -NoLogo",
            "{shell}"
        );
        assert_eq!(load_text("").unwrap().default_shell(), shell);
    }

    #[test]
    fn windows_default_prefers_powershell_7() {
        assert_eq!(pick_windows_shell(true), "pwsh -NoLogo");
        assert_eq!(pick_windows_shell(false), "powershell.exe -NoLogo");
    }

    #[test]
    fn explicit_shell_preserves_arguments() {
        let config = load_text("shell = 'pwsh -NoProfile'\n").unwrap();
        assert_eq!(config.default_shell(), "pwsh -NoProfile");
    }

    #[test]
    fn aurora_toolbar_default_preserves_explicit_choice() {
        assert!(load_text("[theme]\npreset = 'aurora'\n").unwrap().toolbar);
        assert!(
            load_text("toolbar = true\n[theme]\npreset = 'aurora'\n")
                .unwrap()
                .toolbar
        );
        let mut config = Config::default();
        config.set("theme_preset", "aurora").unwrap();
        assert!(config.toolbar);
        config.set("toolbar", "off").unwrap();
        config.set("theme", "studio").unwrap();
        config.set("theme", "aurora").unwrap();
        assert!(!config.toolbar);
        assert!(
            !load_text("toolbar = false\n[theme]\npreset = 'aurora'\n")
                .unwrap()
                .toolbar
        );
        config.set("toolbar", "on").unwrap();
        config.set("theme", "studio").unwrap();
        config.set("theme", "aurora").unwrap();
        assert!(config.toolbar);
    }

    #[test]
    fn sidebar_segments_config_validates_before_use_and_preserves_legacy_templates() {
        let config = load_text(
            r##"
sidebar_pane_template = "legacy:$title"
sidebar_pane_segments = ["$workspace", {template="$task", fg="#abc", bold=false, dim=true}]
"##,
        )
        .unwrap();
        assert_eq!(config.sidebar_pane_template, "legacy:$title");
        assert_eq!(config.sidebar_pane_segments.len(), 2);
        assert!(
            load_text("sidebar_pane_template='old'")
                .unwrap()
                .sidebar_pane_segments
                .is_empty()
        );
        for input in [
            r##"sidebar_pane_segments = [{template="$task", fg="red"}]"##.to_string(),
            r##"sidebar_pane_segments = [{template="$task", bould=true}]"##.to_string(),
            r##"sidebar_pane_segments = [{template="$task", bold="false"}]"##.to_string(),
            "sidebar_pane_segments = [\"\\u001b[31m\"]".into(),
            "sidebar_pane_segments = [\"\\u202e$task\"]".into(),
            format!("sidebar_pane_segments = [{}]", vec!["'x'"; 17].join(",")),
            format!("sidebar_pane_segments = ['{}']", "x".repeat(513)),
        ] {
            assert!(
                load_text(&input).is_err(),
                "accepted invalid config {input}"
            );
        }
    }

    #[test]
    fn pane_utf8_defaults_on_and_can_be_disabled() {
        assert!(Config::default().pane_utf8);
        assert!(load_text("").unwrap().pane_utf8);
        assert!(!crate::server::test_state().cfg.pane_utf8);
        let mut cfg = load_text("pane_utf8 = false").unwrap();
        assert!(!cfg.pane_utf8);
        cfg.set("pane-utf8", "on").unwrap();
        assert!(cfg.pane_utf8);
        assert!(cfg.set("pane_utf8", "invalid").is_err());
    }

    #[test]
    fn toolbar_defaults_parse_and_set() {
        let c = Config::default();
        assert!(c.toolbar && !c.toolbar_fkeys && c.toolbar_buttons.is_empty());
        let c = load_text(
            "toolbar = false\ntoolbar_fkeys = true\n\
             [[toolbar_buttons]]\nlabel = \"build\"\ncommand = \"display built\"\n\
             [[toolbar_buttons]]\nlabel = \"關閉\"\ncommand = \"kill-pane\"\n",
        )
        .unwrap();
        assert!(!c.toolbar && c.toolbar_fkeys);
        assert_eq!(
            c.toolbar_buttons,
            vec![
                ToolbarButton {
                    label: "build".into(),
                    command: "display built".into()
                },
                ToolbarButton {
                    label: "關閉".into(),
                    command: "kill-pane".into()
                },
            ]
        );
        let mut c = Config::default();
        c.set("toolbar", "off").unwrap();
        c.set("toolbar_fkeys", "on").unwrap();
        assert!(!c.toolbar && c.toolbar_fkeys);
        c.set("toolbar", "on").unwrap();
        assert!(c.toolbar);
        assert!(c.set("toolbar", "maybe").is_err());
        assert!(c.set("toolbar-fkeys", "2").is_err());
    }

    #[test]
    fn toolbar_buttons_are_validated_at_load() {
        // TOML basic string with every non-ASCII or control char as a \uXXXX escape, so the
        // invalid labels reach the validator instead of failing the TOML parse
        let quote = |s: &str| {
            let body: String = s
                .chars()
                .map(|c| match c {
                    '"' | '\\' => format!("\\{c}"),
                    ' '..='~' => c.to_string(),
                    _ => format!("\\u{:04X}", c as u32),
                })
                .collect();
            format!("\"{body}\"")
        };
        let button = |label: &str, command: &str| {
            format!(
                "[[toolbar_buttons]]\nlabel = {}\ncommand = {}\n",
                quote(label),
                quote(command)
            )
        };
        assert!(
            toml::from_str::<Config>(&button("a\u{1b}[31m", "new-window")).is_ok(),
            "the escape helper produces valid TOML"
        );
        assert!(load_text(&button(&"x".repeat(24), "new-window")).is_ok());
        assert!(load_text(&button("中文標籤", "split-window -h")).is_ok());
        for bad in [
            button("", "new-window"),
            button("   ", "new-window"),
            button(&"x".repeat(25), "new-window"),
            button(&"中".repeat(13), "new-window"),
            button("a\u{1b}[31m", "new-window"),
            button("\u{202e}abc", "new-window"),
            button("a\u{200f}", "new-window"),
            button("\u{200b}", "new-window"),
            button("a\u{2028}b", "new-window"),
            button("\u{feff}ok", "new-window"),
            button("ok", "no-such-command"),
            button("ok", ""),
            "[[toolbar_buttons]]\nlabel = \"ok\"\n".into(),
            "[[toolbar_buttons]]\nlabel = \"ok\"\ncommand = \"new-window\"\nkey = \"F1\"\n".into(),
            button("ok", "new-window").repeat(13),
        ] {
            assert!(load_text(&bad).is_err(), "accepted invalid toolbar {bad:?}");
        }
        assert!(load_text(&button("ok", "new-window").repeat(12)).is_ok());
    }

    #[test]
    fn parse_config() {
        let c: Config = toml::from_str(
            "prefix = \"C-a\"\nsidebar = true\nunbind = [\"x\"]\n[bind]\n\"C-k\" = \"kill-pane\"\nv = \"split-window -h\"\n",
        )
        .unwrap();
        assert!(c.sidebar);
        assert_eq!(c.prefix_name(), "C-a");
        assert_eq!(c.scrollback, 10000);
        let (b, errs) = c.bindings();
        assert!(errs.is_empty());
        assert!(!b.contains_key("x"));
        assert_eq!(b["C-k"], "kill-pane");
        assert_eq!(b["v"], "split-window -h");
        assert_eq!(b["c"], "new-window");
        let mut c2: Config = toml::from_str("unbind = [\"all\"]\n[bind]\nq = \"nope\"").unwrap();
        let (b2, e2) = c2.bindings();
        assert!(b2.is_empty());
        assert_eq!(e2.len(), 1);
        c2.set("mouse", "off").unwrap();
        assert!(!c2.mouse);
        c2.set("history-limit", "500").unwrap();
        assert_eq!(c2.scrollback, 500);
        assert!(c2.set("prefix", "C-").is_err() || c2.prefix == "C-");
        assert!(c2.set("bogus", "1").is_err());
    }

    #[test]
    fn set_rejects_non_finite_numbers() {
        for raw in ["NaN", "nan", "inf", "-inf", "infinity", "1e400"] {
            let mut c = Config::default();
            let before = (c.scrollback, c.busy_secs, c.sidebar_width);
            for key in ["scrollback", "busy-secs", "sidebar-width"] {
                let err = c.set(key, raw).unwrap_err();
                assert!(err.contains("finite"), "{key}={raw}: {err}");
            }
            assert_eq!((c.scrollback, c.busy_secs, c.sidebar_width), before);
        }
    }

    #[test]
    fn sidebar_side_default_keeps_plain_config_compatible() {
        assert_eq!(Config::default().sidebar_side, SidebarSide::Right);
        assert!(!Config::default().sidebar_side.is_left());
        assert!(Config::default().sidebar_side.is_right());
        assert_eq!(load_text("").unwrap().sidebar_side, SidebarSide::Right);
    }

    #[test]
    fn desktop_profile_uses_left_and_preserves_an_existing_user_file() {
        let root = std::env::temp_dir().join(format!(
            "crewdesk-desktop-profile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join("config.toml");
        ensure_desktop_profile(&path).unwrap();
        let fresh: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(fresh.sidebar_side, SidebarSide::Left);
        let existing = "sidebar_side = 'right'\n# retained user setting\n";
        std::fs::write(&path, existing).unwrap();
        ensure_desktop_profile(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), existing);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn sidebar_side_parses_toml_snake_and_kebab_case() {
        let cfg_right = load_text("sidebar_side = 'right'\n").unwrap();
        assert_eq!(cfg_right.sidebar_side, SidebarSide::Right);
        assert!(cfg_right.sidebar_side.is_right());

        let cfg_kebab = load_text("sidebar-side = 'right'\n").unwrap();
        assert_eq!(cfg_kebab.sidebar_side, SidebarSide::Right);

        let cfg_left = load_text("sidebar_side = 'left'\n").unwrap();
        assert_eq!(cfg_left.sidebar_side, SidebarSide::Left);

        let cfg_kebab_left = load_text("sidebar-side = 'left'\n").unwrap();
        assert_eq!(cfg_kebab_left.sidebar_side, SidebarSide::Left);
    }

    #[test]
    fn sidebar_side_rejects_invalid_toml_values() {
        assert!(load_text("sidebar_side = 'invalid'\n").is_err());
        assert!(load_text("sidebar-side = 'top'\n").is_err());
        assert!(load_text("sidebar_side = true\n").is_err());
    }

    #[test]
    fn sidebar_side_set_option_supports_both_cases_and_rejects_unknown() {
        let mut cfg = Config::default();
        assert_eq!(cfg.sidebar_side, SidebarSide::Right);

        cfg.set("sidebar-side", "right").unwrap();
        assert_eq!(cfg.sidebar_side, SidebarSide::Right);

        cfg.set("sidebar_side", "left").unwrap();
        assert_eq!(cfg.sidebar_side, SidebarSide::Left);

        cfg.set("sidebar-side", "RIGHT").unwrap();
        assert_eq!(cfg.sidebar_side, SidebarSide::Right);

        let err = cfg.set("sidebar-side", "bottom").unwrap_err();
        assert!(
            err.contains("expected left|right"),
            "unexpected error: {err}"
        );

        let err_unknown = cfg.set("sidebar_side", "middle").unwrap_err();
        assert!(
            err_unknown.contains("expected left|right"),
            "unexpected error: {err_unknown}"
        );
    }

    #[test]
    fn attention_config_defaults_toml_and_set() {
        let def = Config::default();
        assert!(def.attention_heuristic);
        assert_eq!(def.attention_quiet_ms, 3000);

        let snake = load_text("attention_heuristic = false\nattention_quiet_ms = 4500\n").unwrap();
        assert!(!snake.attention_heuristic);
        assert_eq!(snake.attention_quiet_ms, 4500);

        let kebab = load_text("attention-heuristic = false\nattention-quiet-ms = 1200\n").unwrap();
        assert!(!kebab.attention_heuristic);
        assert_eq!(kebab.attention_quiet_ms, 1200);

        let mut cfg = Config::default();
        cfg.set("attention-heuristic", "off").unwrap();
        assert!(!cfg.attention_heuristic);
        cfg.set("attention_heuristic", "on").unwrap();
        assert!(cfg.attention_heuristic);
        assert!(cfg.set("attention-heuristic", "maybe").is_err());

        cfg.set("attention-quiet-ms", "5000").unwrap();
        assert_eq!(cfg.attention_quiet_ms, 5000);
        cfg.set("attention_quiet_ms", "0").unwrap();
        assert_eq!(cfg.attention_quiet_ms, 0);
        assert!(cfg.set("attention-quiet-ms", "-1").is_err());
        assert!(cfg.set("attention-quiet-ms", "abc").is_err());
    }

    #[test]
    fn image_links_config_defaults_toml_and_set() {
        use crate::image_preview::ImageLinks;
        assert_eq!(Config::default().image_links, ImageLinks::All);
        assert_eq!(load_text("").unwrap().image_links, ImageLinks::All);

        let snake = load_text(
            "image_links = 'local'
",
        )
        .unwrap();
        assert_eq!(snake.image_links, ImageLinks::Local);
        let kebab = load_text(
            "image-links = 'off'
",
        )
        .unwrap();
        assert_eq!(kebab.image_links, ImageLinks::Off);
        let all = load_text(
            "image-links = 'all'
",
        )
        .unwrap();
        assert_eq!(all.image_links, ImageLinks::All);
        assert!(
            load_text(
                "image-links = 'some'
"
            )
            .is_err()
        );
        assert!(
            load_text(
                "image_links = true
"
            )
            .is_err()
        );

        let mut cfg = Config::default();
        cfg.set("image-links", "off").unwrap();
        assert_eq!(cfg.image_links, ImageLinks::Off);
        cfg.set("image_links", "local").unwrap();
        assert_eq!(cfg.image_links, ImageLinks::Local);
        cfg.set("image-links", " ALL ").unwrap();
        assert_eq!(cfg.image_links, ImageLinks::All);
        let err = cfg.set("image-links", "maybe").unwrap_err();
        assert!(err.contains("expected all|local|off"), "{err}");
        assert_eq!(cfg.image_links, ImageLinks::All);
    }
}
