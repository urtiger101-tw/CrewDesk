//! Ingress inspection for the LAN bridge.
//!
//! Enforces the transport origin boundary: remote LAN clients may never negotiate
//! or receive `image_previews`.
//!
//! The first frame on a newly accepted bridge connection is inspected:
//! - If `Hello(AttachGrid(GridHello))` has `image_previews` in `required_capabilities`,
//!   the bridge fails closed without forwarding anything to local IPC.
//! - If `Hello(AttachGrid(GridHello))` has `image_previews` in `optional_capabilities`,
//!   every occurrence of `image_previews` is stripped, other capabilities and their order
//!   are preserved, and the frame is re-encoded with a corrected u32-LE length prefix.
//! - Any other first frame (different command, non-Hello tag, unparsable JSON, length
//!   exceeding `MAX_FRAME_BYTES`) is forwarded byte-identical.
//! - After the first frame, all subsequent bytes are forwarded transparently via `pump`.

use crate::desktop_protocol::MAX_FRAME_BYTES;
use crate::proto::{ClientMsg, Command};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};

const SCRATCH_SIZE: usize = 8192;
const MAX_INSPECT_BYTES: usize = MAX_FRAME_BYTES as usize + 4;

/// Inspect the first frame on the upstream LAN bridge connection and then pump all
/// remaining bytes transparently.
pub fn pump(
    mut source: impl Read,
    mut destination: impl Write,
    kill: &AtomicBool,
) -> io::Result<()> {
    let mut buf = Vec::with_capacity(1024);
    let mut scratch = [0u8; SCRATCH_SIZE];

    // Read until we have at least the 4-byte length prefix (or EOF / kill).
    while buf.len() < 4 {
        if kill.load(Ordering::Acquire) {
            return Ok(());
        }
        let count = source.read(&mut scratch)?;
        if count == 0 {
            // EOF mid-header: forward what was received and close.
            if !buf.is_empty() {
                destination.write_all(&buf)?;
                destination.flush()?;
            }
            return Ok(());
        }
        buf.extend_from_slice(&scratch[..count]);
    }

    let frame_len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if frame_len > MAX_FRAME_BYTES as usize {
        // Length over the bound: forward everything read so far byte-identical,
        // then transparently pump the rest of the stream.
        destination.write_all(&buf)?;
        destination.flush()?;
        return transparent_pump(source, destination, kill);
    }

    let total_frame_len = 4 + frame_len;
    while buf.len() < total_frame_len {
        if kill.load(Ordering::Acquire) {
            return Ok(());
        }
        // Never buffer more than MAX_FRAME_BYTES + 4.
        let max_read = (MAX_INSPECT_BYTES - buf.len()).min(SCRATCH_SIZE);
        let count = source.read(&mut scratch[..max_read])?;
        if count == 0 {
            // EOF mid-body: forward what was received and close without panicking.
            destination.write_all(&buf)?;
            destination.flush()?;
            return Ok(());
        }
        buf.extend_from_slice(&scratch[..count]);
    }

    let (first_frame, trailing) = buf.split_at(total_frame_len);
    let json_bytes = &first_frame[4..];

    match serde_json::from_slice::<ClientMsg>(json_bytes) {
        Ok(ClientMsg::Hello(Command::AttachGrid(mut grid_hello))) => {
            if grid_hello
                .required_capabilities
                .iter()
                .any(|cap| cap == "image_previews")
            {
                // Required image_previews: fail closed with nothing written.
                return Ok(());
            }
            grid_hello
                .optional_capabilities
                .retain(|cap| cap != "image_previews");

            let re_encoded = serde_json::to_vec(&ClientMsg::Hello(Command::AttachGrid(grid_hello)))
                .map_err(io::Error::other)?;
            let new_len = (re_encoded.len() as u32).to_le_bytes();
            destination.write_all(&new_len)?;
            destination.write_all(&re_encoded)?;
        }
        _ => {
            // Non-grid hello, unknown command, or unparsable JSON: forward byte-identical.
            destination.write_all(first_frame)?;
        }
    }

    // Trailing bytes arriving in the same read as the first frame tail are preserved verbatim.
    if !trailing.is_empty() {
        destination.write_all(trailing)?;
    }
    destination.flush()?;

    // Revert to transparent pump for the rest of the connection.
    transparent_pump(source, destination, kill)
}

fn transparent_pump(
    mut source: impl Read,
    mut destination: impl Write,
    kill: &AtomicBool,
) -> io::Result<()> {
    let mut bytes = [0u8; SCRATCH_SIZE];
    while !kill.load(Ordering::Acquire) {
        let count = source.read(&mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        if kill.load(Ordering::Acquire) {
            return Ok(());
        }
        destination.write_all(&bytes[..count])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_protocol::{GridHello, Viewport};
    use std::io::Cursor;

    fn encode_msg(msg: &ClientMsg) -> Vec<u8> {
        let json = serde_json::to_vec(msg).unwrap();
        let mut wire = Vec::with_capacity(4 + json.len());
        wire.extend_from_slice(&(json.len() as u32).to_le_bytes());
        wire.extend_from_slice(&json);
        wire
    }

    #[test]
    fn optional_image_previews_stripped_other_capabilities_and_fields_kept() {
        let hello = GridHello {
            request_id: 999,
            locale: "zh-TW".into(),
            theme: "custom-dark".into(),
            viewport: Viewport {
                cols: 120,
                rows: 40,
            },
            required_capabilities: vec!["base".into(), "full".into()],
            optional_capabilities: vec![
                "alpha".into(),
                "image_previews".into(),
                "beta".into(),
                "image_previews".into(),
                "gamma".into(),
            ],
            ..Default::default()
        };

        let wire = encode_msg(&ClientMsg::Hello(Command::AttachGrid(hello)));
        let mut source = Cursor::new(wire);
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert!(!destination.is_empty());
        assert!(destination.len() >= 4);
        let frame_len = u32::from_le_bytes([
            destination[0],
            destination[1],
            destination[2],
            destination[3],
        ]) as usize;
        assert_eq!(destination.len(), 4 + frame_len);

        let parsed: ClientMsg = serde_json::from_slice(&destination[4..]).unwrap();
        let ClientMsg::Hello(Command::AttachGrid(res)) = parsed else {
            panic!("expected ClientMsg::Hello(Command::AttachGrid)");
        };

        assert_eq!(res.request_id, 999);
        assert_eq!(res.locale, "zh-TW");
        assert_eq!(res.theme, "custom-dark");
        assert_eq!(
            res.viewport,
            Viewport {
                cols: 120,
                rows: 40
            }
        );
        assert_eq!(res.required_capabilities, vec!["base", "full"]);
        assert_eq!(res.optional_capabilities, vec!["alpha", "beta", "gamma"]);
    }

    #[test]
    fn required_image_previews_fails_closed_with_nothing_written() {
        let hello = GridHello {
            required_capabilities: vec!["full".into(), "image_previews".into()],
            optional_capabilities: vec!["other".into()],
            ..Default::default()
        };

        let wire = encode_msg(&ClientMsg::Hello(Command::AttachGrid(hello)));
        let mut source = Cursor::new(wire);
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert!(
            destination.is_empty(),
            "destination should have received 0 bytes on fail-closed"
        );
    }

    #[test]
    fn non_grid_hello_forwarded_byte_identical() {
        let msg = ClientMsg::Hello(Command::List);
        let wire = encode_msg(&msg);

        let mut input = wire.clone();
        input.extend_from_slice(b"subsequent_stream_data");

        let mut source = Cursor::new(input.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, input);
    }

    #[test]
    fn garbage_json_forwarded_byte_identical() {
        let garbage = b"not valid json at all!";
        let mut input = Vec::new();
        input.extend_from_slice(&(garbage.len() as u32).to_le_bytes());
        input.extend_from_slice(garbage);
        input.extend_from_slice(b"and more bytes");

        let mut source = Cursor::new(input.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, input);
    }

    #[test]
    fn over_bound_length_forwarded_byte_identical() {
        let over_bound = MAX_FRAME_BYTES + 1024;
        let mut input = Vec::new();
        input.extend_from_slice(&over_bound.to_le_bytes());
        input.extend_from_slice(b"payload exceeding bound");

        let mut source = Cursor::new(input.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, input);
    }

    struct OneByteReader<R>(R);
    impl<R: Read> Read for OneByteReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            self.0.read(&mut buf[..1])
        }
    }

    #[test]
    fn frame_split_into_one_byte_reads() {
        let hello = GridHello {
            optional_capabilities: vec!["image_previews".into(), "allowed".into()],
            ..Default::default()
        };

        let wire = encode_msg(&ClientMsg::Hello(Command::AttachGrid(hello)));
        let mut source = OneByteReader(Cursor::new(wire));
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        let parsed: ClientMsg = serde_json::from_slice(&destination[4..]).unwrap();
        let ClientMsg::Hello(Command::AttachGrid(res)) = parsed else {
            panic!("expected AttachGrid");
        };
        assert_eq!(res.optional_capabilities, vec!["allowed"]);
    }

    #[test]
    fn trailing_bytes_in_same_read_preserved() {
        let hello = GridHello {
            optional_capabilities: vec!["image_previews".into(), "allowed".into()],
            ..Default::default()
        };

        let mut wire = encode_msg(&ClientMsg::Hello(Command::AttachGrid(hello)));
        let trailing = b"__TAIL_PRESERVED_VERBATIM__";
        wire.extend_from_slice(trailing);

        let mut source = Cursor::new(wire);
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        // Destination must end with trailing bytes verbatim.
        assert!(destination.ends_with(trailing));
        let frame_bytes = &destination[..destination.len() - trailing.len()];
        let parsed: ClientMsg = serde_json::from_slice(&frame_bytes[4..]).unwrap();
        let ClientMsg::Hello(Command::AttachGrid(res)) = parsed else {
            panic!("expected AttachGrid");
        };
        assert_eq!(res.optional_capabilities, vec!["allowed"]);
    }

    #[test]
    fn eof_mid_header() {
        let input = vec![0x12, 0x34];
        let mut source = Cursor::new(input.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, input);
    }

    #[test]
    fn eof_mid_body() {
        let mut input = Vec::new();
        input.extend_from_slice(&100u32.to_le_bytes());
        input.extend_from_slice(b"short body");

        let mut source = Cursor::new(input.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, input);
    }

    #[test]
    fn kill_honoured_while_waiting() {
        let mut input = Vec::new();
        input.extend_from_slice(&100u32.to_le_bytes());
        input.extend_from_slice(b"some body");

        let mut source = Cursor::new(input);
        let mut destination = Vec::new();
        let kill = AtomicBool::new(true);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert!(destination.is_empty());
    }

    #[test]
    fn padded_oversized_attach_grid_forwarded_byte_identical_and_rejected_by_daemon_read_hello() {
        let hello = GridHello {
            theme: "x".repeat(MAX_FRAME_BYTES as usize + 10),
            ..Default::default()
        };
        let wire = encode_msg(&ClientMsg::Hello(Command::AttachGrid(hello)));

        let mut source = Cursor::new(wire.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, wire);
        let err = crate::proto::read_hello(&mut destination.as_slice()).unwrap_err();
        assert!(
            err.to_string().contains("GUI frame exceeds")
                || err.to_string().contains("message too large"),
            "expected daemon rejection, got: {err}"
        );
    }

    #[test]
    fn non_utf8_forwarded_byte_identical_and_rejected_by_daemon_read_hello() {
        let invalid_utf8 = vec![0xff, 0xfe, 0xfd, 0x00, 0x80];
        let mut wire = Vec::new();
        wire.extend_from_slice(&(invalid_utf8.len() as u32).to_le_bytes());
        wire.extend_from_slice(&invalid_utf8);

        let mut source = Cursor::new(wire.clone());
        let mut destination = Vec::new();
        let kill = AtomicBool::new(false);

        pump(&mut source, &mut destination, &kill).unwrap();

        assert_eq!(destination, wire);
        assert!(crate::proto::read_hello(&mut destination.as_slice()).is_err());
    }
}
