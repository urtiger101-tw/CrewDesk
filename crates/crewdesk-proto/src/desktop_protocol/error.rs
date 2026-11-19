use super::*;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Diagnostics deliberately contain no terminal/session content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridError {
    UnsupportedVersion,
    UnsupportedCapability,
    LimitExceeded,
    InvalidRequest,
    InvalidGeometry,
    InvalidCell,
    InvalidWidePair,
    WrongEpoch,
    WrongSequence,
    WrongBase,
    MissingChunk,
    OverlappingSpan,
    HistoryChanged,
    StaleTarget,
    IncompleteTransaction,
    UnexpectedMessage,
    AwaitingAck,
    ResumeUnavailable,
    InputUnavailable,
    SpawnFailed,
}

impl fmt::Display for GridError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for GridError {}

pub(super) fn bounded_string(value: &str) -> Result<(), GridError> {
    if value.is_empty() || value.len() > MAX_METADATA_BYTES {
        Err(GridError::LimitExceeded)
    } else {
        Ok(())
    }
}

/// Maximum bytes of a user-entered tab or workspace name.
pub const MAX_DISPLAY_NAME_BYTES: usize = 64;

/// Validate a user-entered tab/workspace name sent in a rename action.
/// Rejects empty or whitespace-only names, names over
/// [`MAX_DISPLAY_NAME_BYTES`], leading/trailing whitespace, control characters
/// and bidirectional override/isolate characters. Both the GUI (before sending)
/// and the daemon (before mutating) call this; the daemon is authoritative.
pub fn validate_display_name(name: &str) -> Result<(), GridError> {
    if name.trim().is_empty() || name.trim() != name {
        return Err(GridError::InvalidRequest);
    }
    if name.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(GridError::LimitExceeded);
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err(GridError::InvalidRequest);
    }
    Ok(())
}
