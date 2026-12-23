//! Portable, bounded CrewDesk grid transport. Terminal state comes only from the daemon.
//!
//! Add these DTOs under distinct AttachGrid/Grid tags; do not change legacy TUI framing.
//! A receiver commits only SnapshotEnd after validating the entire transaction. Callers
//! must disable pane-directed input while `TransactionAssembler::is_stale()` is true.
use std::time::Duration;

pub const GRID_PROTOCOL: &str = "crewdesk-grid";
pub const MAX_FRAME_BYTES: u32 = 1024 * 1024;
pub const ACK_TIMEOUT: Duration = Duration::from_secs(10);
// Leave room for the enclosing legacy ServerMsg::Grid tag without depending on it.
const ENVELOPE_RESERVE: usize = 64;
const MAX_METADATA_BYTES: usize = 256;
const MAX_METADATA_ITEMS: usize = 256;

#[cfg(test)]
use std::io::{self, Read};
#[cfg(test)]
use std::time::Instant;

mod action;
mod codec;
mod error;
mod frame;
mod grid;
mod handshake;
mod input;
mod message;
mod outbox;
mod packed;
mod size;
mod transaction;

pub use action::*;
pub use codec::*;
pub use error::*;
pub use frame::*;
pub use grid::*;
pub use handshake::*;
pub use input::*;
pub use message::*;
pub use outbox::*;
pub use packed::*;
pub use transaction::*;

#[cfg(test)]
mod account_wire_tests;
#[cfg(test)]
mod profile_wire_tests;
#[cfg(test)]
mod tests;
