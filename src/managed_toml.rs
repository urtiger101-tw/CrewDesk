//! Small CrewDesk-managed TOML registries (`profiles.toml`, `accounts.toml`): bounded reads,
//! and edits under the shared storage lock with an atomic, private write.
use crate::api::ApiError;
use std::path::Path;

/// Largest managed registry file, read or written.
pub(crate) const LIMIT: usize = 1024 * 1024;

/// Read `path` as UTF-8 text of at most [`LIMIT`] bytes. `None` when the file does not exist.
/// I/O failures use `code`; an oversized or non-UTF-8 file is an invalid-argument error.
pub(crate) fn read_bounded(path: &Path, code: &str) -> Result<Option<String>, ApiError> {
    use std::io::Read;
    let label = file_label(path);
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ApiError::new(code, format!("cannot open {label}"))),
    };
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ApiError::new(code, format!("cannot read {label}")))?;
    if bytes.len() > LIMIT {
        return Err(ApiError::invalid(format!("{label} exceeds 1 MiB")));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| ApiError::invalid(format!("invalid {label}; original preserved")))
}

/// Run `change` under the storage lock of `path`'s directory. `change` returns its result and
/// the new file text, which replaces `path` atomically with a private ACL.
pub(crate) fn edit_locked<T>(
    path: &Path,
    code: &str,
    change: impl FnOnce() -> anyhow::Result<(T, String)>,
) -> Result<T, ApiError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ApiError::invalid("invalid managed file path"))?;
    crate::net::devices::with_profile_lock(parent, |locked| {
        let (result, text) = change()?;
        if text.len() > LIMIT {
            anyhow::bail!("{name} exceeds 1 MiB");
        }
        locked.write_atomic(name, text.as_bytes())?;
        Ok(result)
    })
    .map_err(|e| ApiError::new(code, e.to_string()))
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "managed file".into())
}
