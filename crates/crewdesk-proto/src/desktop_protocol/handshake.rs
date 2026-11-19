use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridVersion {
    pub major: u16,
    pub minor: u16,
}

pub const GRID_VERSION: GridVersion = GridVersion { major: 1, minor: 0 };

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridLimits {
    pub frame_bytes: u32,
    pub pending_bytes: u32,
    pub staging_bytes: u32,
    pub max_cols: u16,
    pub max_rows: u16,
    pub max_panes: u16,
    pub max_cell_bytes: u16,
    pub max_text_bytes: u32,
    pub max_history_rows: u16,
}

impl Default for GridLimits {
    fn default() -> Self {
        Self {
            frame_bytes: MAX_FRAME_BYTES,
            pending_bytes: 8 * 1024 * 1024,
            staging_bytes: 32 * 1024 * 1024,
            max_cols: 512,
            max_rows: 256,
            max_panes: 16,
            max_cell_bytes: 256,
            max_text_bytes: 256 * 1024,
            max_history_rows: 256,
        }
    }
}

impl GridLimits {
    pub fn validate(&self) -> Result<(), GridError> {
        let hard = Self::default();
        if self.frame_bytes < 2048
            || self.frame_bytes > hard.frame_bytes
            || self.pending_bytes < self.frame_bytes
            || self.pending_bytes > hard.pending_bytes
            || self.staging_bytes < self.frame_bytes
            || self.staging_bytes > hard.staging_bytes
            || self.max_cols == 0
            || self.max_cols > hard.max_cols
            || self.max_rows == 0
            || self.max_rows > hard.max_rows
            || self.max_panes == 0
            || self.max_panes > hard.max_panes
            || self.max_cell_bytes == 0
            || self.max_cell_bytes > hard.max_cell_bytes
            || self.max_text_bytes == 0
            || self.max_text_bytes > hard.max_text_bytes
            || self.max_history_rows == 0
            || self.max_history_rows > hard.max_history_rows
        {
            return Err(GridError::LimitExceeded);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridHello {
    pub request_id: u64,
    pub protocol: String,
    pub versions: Vec<GridVersion>,
    pub required_capabilities: Vec<String>,
    pub optional_capabilities: Vec<String>,
    pub viewport: Viewport,
    pub workspace_id: Option<u64>,
    pub expected_daemon_epoch: Option<String>,
    pub create: bool,
    pub locale: String,
    pub theme: String,
    pub receive_limits: GridLimits,
}

impl Default for GridHello {
    fn default() -> Self {
        Self {
            request_id: 1,
            protocol: GRID_PROTOCOL.into(),
            versions: vec![GRID_VERSION],
            required_capabilities: vec!["full".into()],
            optional_capabilities: Vec::new(),
            viewport: Viewport { cols: 80, rows: 24 },
            workspace_id: None,
            expected_daemon_epoch: None,
            create: false,
            locale: "zh-TW".into(),
            theme: "dark".into(),
            receive_limits: GridLimits::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridWelcome {
    pub request_id: u64,
    pub protocol: String,
    pub version: GridVersion,
    pub daemon_epoch: String,
    pub client_id: u64,
    pub enabled_capabilities: Vec<String>,
    pub limits: GridLimits,
    pub terminal_engine: String,
    pub terminal_version: String,
    pub attributes: Vec<String>,
    pub modes: Vec<String>,
    pub focus_model: String,
    pub resize_policy: String,
}

/// Negotiate only capabilities the integration actually implements (W1 may be full-only).
pub fn negotiate(
    hello: &GridHello,
    daemon_epoch: &str,
    client_id: u64,
    supported_capabilities: &[&str],
) -> Result<GridWelcome, GridError> {
    hello.receive_limits.validate()?;
    bounded_string(daemon_epoch)?;
    if hello.protocol != GRID_PROTOCOL
        || hello.versions.is_empty()
        || hello.versions.len() > 16
        || !hello.versions.iter().any(|v| v.major == GRID_VERSION.major)
    {
        return Err(GridError::UnsupportedVersion);
    }
    if hello.create || hello.viewport.cols == 0 || hello.viewport.rows == 0 {
        return Err(GridError::InvalidRequest);
    }
    if hello
        .expected_daemon_epoch
        .as_deref()
        .is_some_and(|epoch| epoch != daemon_epoch)
    {
        return Err(GridError::WrongEpoch);
    }
    bounded_string(&hello.locale)?;
    bounded_string(&hello.theme)?;
    if hello.required_capabilities.len() + hello.optional_capabilities.len() > 32 {
        return Err(GridError::LimitExceeded);
    }
    let mut enabled = BTreeSet::new();
    for (required, capabilities) in [
        (true, &hello.required_capabilities),
        (false, &hello.optional_capabilities),
    ] {
        for capability in capabilities {
            bounded_string(capability)?;
            if supported_capabilities.contains(&capability.as_str()) {
                enabled.insert(capability.clone());
            } else if required {
                return Err(GridError::UnsupportedCapability);
            }
        }
    }
    Ok(GridWelcome {
        request_id: hello.request_id,
        protocol: GRID_PROTOCOL.into(),
        version: GRID_VERSION,
        daemon_epoch: daemon_epoch.into(),
        client_id,
        enabled_capabilities: enabled.into_iter().collect(),
        limits: hello.receive_limits.clone(),
        terminal_engine: "vt100".into(),
        terminal_version: "0.16.2".into(),
        attributes: ["bold", "dim", "italic", "underline", "inverse"]
            .map(str::to_owned)
            .to_vec(),
        modes: [
            "alternate_screen",
            "application_cursor",
            "application_keypad",
            "bracketed_paste",
            "mouse",
        ]
        .map(str::to_owned)
        .to_vec(),
        focus_model: "shared".into(),
        resize_policy: "last-explicit-foreground".into(),
    })
}
