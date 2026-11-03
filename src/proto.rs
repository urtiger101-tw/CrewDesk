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

pub fn write_msg<T: Serialize>(w: &mut dyn Write, msg: &T) -> io::Result<()> {
    let data = serde_json::to_vec(msg).map_err(io::Error::other)?;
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
    if len > 64 * 1024 * 1024 {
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
}
