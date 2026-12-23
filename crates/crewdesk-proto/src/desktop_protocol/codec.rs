use super::*;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

struct LimitedWriter {
    bytes: Vec<u8>,
    limit: usize,
    count: usize,
    retain: bool,
}

impl Write for LimitedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self
            .count
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limit)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "grid frame exceeds negotiated limit",
                )
            })?;
        if self.retain {
            self.bytes.extend_from_slice(bytes);
        }
        self.count = count;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// Bytes serialized by [`encoded_size`] on this thread; lets tests bound encoder work
    /// deterministically instead of timing it.
    pub(super) static ENCODED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn encoded_size<T: Serialize>(value: &T, limit: usize) -> Result<usize, GridError> {
    let mut writer = LimitedWriter {
        bytes: Vec::new(),
        limit,
        count: 0,
        retain: false,
    };
    let result = serde_json::to_writer(&mut writer, value);
    #[cfg(test)]
    ENCODED_BYTES.with(|bytes| bytes.set(bytes.get() + writer.count));
    result.map_err(|_| GridError::LimitExceeded)?;
    Ok(writer.count)
}

/// Whether `value` serializes within one frame of `frame_bytes`, measured exactly as
/// [`write_frame`] measures it, so a message that passes never fails to be written.
pub fn fits_frame<T: Serialize>(value: &T, frame_bytes: u32) -> bool {
    encoded_size(value, frame_bytes.min(MAX_FRAME_BYTES) as usize).is_ok()
}

/// Length is checked before any allocation based on the untrusted header.
pub fn read_frame<T: DeserializeOwned>(reader: &mut dyn Read, frame_bytes: u32) -> io::Result<T> {
    read_frame_sized(reader, frame_bytes).map(|(value, _)| value)
}

/// [`read_frame`] that also returns the payload length the header declared.
pub fn read_frame_sized<T: DeserializeOwned>(
    reader: &mut dyn Read,
    frame_bytes: u32,
) -> io::Result<(T, usize)> {
    let cap = frame_bytes.min(MAX_FRAME_BYTES);
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let size = u32::from_le_bytes(header);
    if size == 0 || size > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid grid frame length",
        ));
    }
    let mut bytes = vec![0; size as usize];
    reader.read_exact(&mut bytes)?;
    let value = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    Ok((value, bytes.len()))
}

pub fn write_frame<T: Serialize>(
    writer: &mut dyn Write,
    value: &T,
    frame_bytes: u32,
) -> io::Result<()> {
    let mut data = LimitedWriter {
        bytes: Vec::new(),
        limit: frame_bytes.min(MAX_FRAME_BYTES) as usize,
        count: 0,
        retain: true,
    };
    serde_json::to_writer(&mut data, value).map_err(io::Error::other)?;
    writer.write_all(&(data.count as u32).to_le_bytes())?;
    writer.write_all(&data.bytes)?;
    writer.flush()
}
