//! Structured stdio adapters for coding agents.
//!
//! One independent codec per provider family turns the agent's stdout lines into the shared
//! [`Event`] model and turns caller actions into lines to write. Codecs never do IO; the
//! [`transport`] module owns the child process. See `docs/design/agent-protocol-adapters.md`.

pub mod acp;
pub mod claude;
pub mod codex;
pub mod event;
mod grapheme;
mod questions;
pub mod transport;

pub use event::*;

// Check the reply envelope before a codec consumes the outstanding request ID.
fn has_reply_payload(frame: &serde_json::Map<String, serde_json::Value>) -> bool {
    match (frame.get("result"), frame.get("error")) {
        (Some(_), None) => true,
        (None, Some(error)) => error
            .get("message")
            .is_some_and(serde_json::Value::is_string),
        _ => false,
    }
}

/// Build the codec for `provider`.
pub fn codec(provider: Provider) -> Box<dyn Codec + Send> {
    match provider {
        Provider::Claude => Box::new(claude::ClaudeCodec::new()),
        Provider::Codex => Box::new(codex::CodexCodec::new()),
        Provider::Acp(flavor) => Box::new(acp::AcpCodec::new(flavor)),
    }
}
