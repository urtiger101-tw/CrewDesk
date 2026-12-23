//! Wire protocol between client and server: u32-LE length prefix + JSON.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
mod hello;
pub(crate) use hello::read_hello;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Command {
    AttachGrid(crate::desktop_protocol::GridHello),
    Attach {
        session: Option<String>,
        create: bool,
        cols: u16,
        rows: u16,
        cwd: Option<String>,
        /// create the session without attaching (new -d)
        #[serde(default)]
        detached: bool,
        /// client terminal capabilities (NO_COLOR, TERM=dumb, ASCII)
        #[serde(default)]
        env: crate::theme::ClientEnv,
    },
    /// Attach one existing stable ID. A distinct variant makes older daemons
    /// reject the request instead of ignoring an unknown field and choosing a
    /// different session. Legacy name-based Attach remains wire-compatible.
    AttachWorkspace {
        workspace_id: usize,
        cols: u16,
        rows: u16,
        #[serde(default)]
        env: crate::theme::ClientEnv,
    },
    /// A cached federation target is valid only in its observed daemon lifetime.
    /// Keep a distinct tag: old AttachWorkspace readers ignore unknown fields.
    AttachWorkspaceEpoch {
        workspace_id: usize,
        epoch: String,
        cols: u16,
        rows: u16,
        #[serde(default)]
        env: crate::theme::ClientEnv,
    },
    List,
    Kill {
        session: String,
    },
    KillServer,
    /// Run a server command (source-file, set, bind-key ...)
    Run {
        line: String,
    },
    /// herdr-style automation request (`crew pane ...`, `agent ...`)
    Api(crate::api::Request),
}

#[derive(Serialize, Deserialize, Debug)]
pub enum ClientMsg {
    Hello(Command),
    Grid(crate::desktop_protocol::GridClientMessage),
    Event(crossterm::event::Event),
}

#[derive(Serialize, Deserialize, Debug)]
pub enum ServerMsg {
    Grid(Box<crate::desktop_protocol::GridServerMessage>),
    Output(String),
    Text(String),
    Exit(String),
    Error(String),
    Api(crate::api::ApiResult),
}

/// Largest frame either direction accepts.
const MAX_MSG: usize = 64 * 1024 * 1024;

pub fn write_msg<T: Serialize>(w: &mut dyn Write, msg: &T) -> io::Result<()> {
    write_limited(w, msg, MAX_MSG)
}

/// Refuses an oversized message before any byte is written, so the peer's
/// `read_msg` limit is never hit mid-stream and the length cast cannot truncate.
fn write_limited<T: Serialize>(w: &mut dyn Write, msg: &T, limit: usize) -> io::Result<()> {
    let data = serde_json::to_vec(msg).map_err(io::Error::other)?;
    if data.len() > limit {
        return Err(io::Error::other("message too large"));
    }
    let mut buf = Vec::with_capacity(data.len() + 4);
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
    buf.extend_from_slice(&data);
    w.write_all(&buf)?;
    w.flush()
}

pub fn read_msg<T: DeserializeOwned>(r: &mut dyn Read) -> io::Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_MSG {
        return Err(io::Error::other("message too large"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let mut v = Vec::new();
        write_msg(&mut v, &ServerMsg::Text("hi".into())).unwrap();
        let m: ServerMsg = read_msg(&mut &v[..]).unwrap();
        assert!(matches!(m, ServerMsg::Text(s) if s == "hi"));
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// The framing limit is checked against encoded bytes before sending the
        /// length prefix, even when escaping expands the message (fd2afb0).
        #[test]
        fn prop_wire_limits_encoded_size_before_writing_any_bytes(
            message in "[a-z界\"\\\\\n]{1,40}",
            adjustment in -2i32..=2,
        ) {
            let size = serde_json::to_vec(&message).unwrap().len();
            let limit = (size as i32 + adjustment) as usize;
            let mut bytes = Vec::new();
            let result = write_limited(&mut bytes, &message, limit);
            if adjustment < 0 {
                let error = result.unwrap_err();
                prop_assert_eq!(error.to_string(), "message too large");
                prop_assert!(bytes.is_empty());
            } else {
                result.unwrap();
                let decoded: String = read_msg(&mut bytes.as_slice()).unwrap();
                prop_assert_eq!(decoded, message);
            }
        }
    }

    #[test]
    fn oversized_message_is_refused_before_any_byte_is_written() {
        let msg = ServerMsg::Text("x".repeat(100));
        let mut v = Vec::new();
        let err = write_limited(&mut v, &msg, 50).unwrap_err();
        assert_eq!(err.to_string(), "message too large");
        assert!(v.is_empty());
        write_limited(&mut v, &msg, 1000).unwrap();
        let m: ServerMsg = read_msg(&mut &v[..]).unwrap();
        assert!(matches!(m, ServerMsg::Text(s) if s.len() == 100));
    }
}
