# W1 Sidebar Configuration Handoff (CD-W1-SIDEBAR-CONFIG)

## 1. Overview & Ownership

- **Author Worktree**: `D:/CrewDesk-w1-sidebar`
- **Branch**: `work/w1-sidebar` (base: `579f96d`)
- **Exclusive Write Scope**:
  - `src/config.rs`
  - `docs/team/crewdesk/w1/sidebar-config-handoff.md`
- **Lead Integration Scope**: Render, layout, mouse routing, and UI wiring.
- **Task ID**: `CD-W1-SIDEBAR-CONFIG`
- **Contract Baseline**: `D:/CrewDesk/docs/team/crewdesk/brief.md` & `D:/CrewDesk/docs/design/crewdesk-spec.md`

---

## 2. API & Enum Specification

The typed configuration interface for sidebar placement is implemented in `src/config.rs`:

### Enum Definition (`src/config.rs`)

```rust
/// Placement side of the sidebar in the TUI / GUI layout.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarSide {
    #[serde(alias = "LEFT", alias = "Left")]
    Left,
    #[serde(alias = "RIGHT", alias = "Right")]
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

impl Default for SidebarSide {
    fn default() -> Self {
        SidebarSide::Left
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
```

### Config Struct Field (`Config`)

```rust
pub struct Config {
    // ...
    /// Show herdr-like sidebar with pane/agent status
    pub sidebar: bool,
    /// Placement side of the sidebar: left (default in CrewDesk) | right (Crew compatibility)
    #[serde(alias = "sidebar-side")]
    pub sidebar_side: SidebarSide,
    pub sidebar_width: u16,
    // ...
}
```

### Default Value

In `impl Default for Config`:
```rust
sidebar: false,
sidebar_side: SidebarSide::Left, // CrewDesk default: left
sidebar_width: 28,
```

### Runtime Command / Option Setting (`Config::set`)

```rust
"sidebar-side" => {
    self.sidebar_side = val.parse()?;
}
```
Normalized by `key.replace('_', "-")`, supporting both `sidebar-side` and `sidebar_side`.

---

## 3. TOML & Command Support Matrix

| Interface | Syntax | Value | Behavior |
|---|---|---|---|
| **TOML Primary** | `sidebar_side = "left"` / `sidebar_side = "right"` | `"left"` / `"right"` | Deserializes directly into `config.sidebar_side` |
| **TOML Kebab Alias** | `sidebar-side = "left"` / `sidebar-side = "right"` | `"left"` / `"right"` | Handled via `#[serde(alias = "sidebar-side")]` |
| **CLI / Command** | `set-option sidebar-side left` / `right` | `left` / `right` | Mutates runtime `config.sidebar_side` via `FromStr` |
| **CLI Alias** | `set sidebar_side left` / `right` | `left` / `right` | Normalized via `key.replace('_', '-')` |
| **Case-Insensitive** | `set-option sidebar-side RIGHT` | `"RIGHT"`, `"Right"` | Accepted via case-insensitive `from_str` |
| **Invalid Value** | `sidebar-side = "top"` or `set sidebar-side top` | Any invalid string | Returns clear error: `"sidebar-side: expected left|right, got <val>"` |

---

## 4. Regression Test Suite (`src/config.rs`)

Inline pure unit tests added to `mod tests` in `src/config.rs`:

1. `sidebar_side_default_is_left`: Verifies `Config::default().sidebar_side == SidebarSide::Left`, `is_left() == true`, `is_right() == false`, and empty TOML defaults to `SidebarSide::Left`.
2. `sidebar_side_parses_toml_snake_and_kebab_case`: Verifies both `sidebar_side` (snake_case) and `sidebar-side` (kebab-case) for both `"left"` and `"right"`.
3. `sidebar_side_rejects_invalid_toml_values`: Verifies that invalid string (`"invalid"`, `"top"`) or wrong type (`true`) fails TOML deserialization.
4. `sidebar_side_set_option_supports_both_cases_and_rejects_unknown`: Verifies `config.set("sidebar-side", ...)` and `config.set("sidebar_side", ...)`, uppercase `"RIGHT"`, and asserts error messages for invalid values (`"sidebar-side: expected left|right, got bottom"`).

---

## 5. File Manifest & Hashes

| Path | SHA256 | Description |
|---|---|---|
| `src/config.rs` | `7573A44F3413D05E6D065A7DCFBE141450B0214B6F9B2EE15BD1DFBA6610CF78` | Typed `SidebarSide` enum, `Config` struct field, default, `set` dispatch, and inline unit tests |
| `docs/team/crewdesk/w1/sidebar-config-handoff.md` | *(Self-referential deliverable; SHA256 reported in turn handoff)* | Handoff specification, API names, support matrix, and NOT_RUN declaration |

---

## 6. NOT_RUN Status & Integration Boundaries

In strict accordance with `RULE id=BOUNDARY`:
- **Cargo commands (`cargo check`, `cargo test`, `cargo build`)**: **NOT_RUN**
- **Git mutations (`commit`, `push`, `merge`, `rebase`)**: **NOT_RUN**
- **Process / CLI execution (`crewdesk-cli.exe`, `crew.exe`, daemons, IPC)**: **NOT_RUN**
- **Live endpoints (`crew-eda.sock`, Crew state)**: **NOT_TOUCHED**
- **Manifest / lockfile modifications**: **NONE**
- **Author Self-Approval**: **FORBIDDEN**; this handoff is delivered to Lead for independent verification and layout wiring.
