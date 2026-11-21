//! The stable `lan/.lock` and every LAN state read or write made while holding it.
use super::token::random_hex;
use anyhow::{Context, Result, anyhow, bail};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

const LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// This value exists only while the stable `lan/.lock` is held. All LAN writers
/// use that same lock, including writes to different state files.
pub struct LockedLan<'a> {
    dir: &'a Path,
}

pub fn with_lan_lock<T>(dir: &Path, change: impl FnOnce(&LockedLan<'_>) -> Result<T>) -> Result<T> {
    crate::net::permissions::ensure_lan_dir(dir)
        .map_err(|error| anyhow!("LAN storage permissions: {error}"))?;
    with_file_lock(dir, change)
}

pub(crate) fn with_profile_lock<T>(
    dir: &Path,
    change: impl FnOnce(&LockedLan<'_>) -> Result<T>,
) -> Result<T> {
    fs::create_dir_all(dir)?;
    with_file_lock(dir, change)
}

pub(super) fn with_file_lock<T>(
    dir: &Path,
    change: impl FnOnce(&LockedLan<'_>) -> Result<T>,
) -> Result<T> {
    with_file_lock_timeout(dir, LOCK_TIMEOUT, change)
}

pub(super) fn with_file_lock_timeout<T>(
    dir: &Path,
    timeout: std::time::Duration,
    change: impl FnOnce(&LockedLan<'_>) -> Result<T>,
) -> Result<T> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options.open(dir.join(".lock"))?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(fs::TryLockError::WouldBlock) => bail!("private storage lock timed out"),
            Err(fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    let result = change(&LockedLan { dir });
    drop(lock);
    result
}

impl LockedLan<'_> {
    pub fn read_optional(&self, name: &str, max: u64) -> Result<Option<Vec<u8>>> {
        let file = match File::open(self.dir.join(name)) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("open LAN state"),
        };
        crate::net::permissions::verify_private(&self.dir.join(name), false)
            .map_err(|error| anyhow!("private state permissions: {error}"))?;
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            bail!("LAN state exceeds its size limit");
        }
        Ok(Some(bytes))
    }

    pub fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let temporary = self
            .dir
            .join(format!(".{name}-{}.tmp", random_hex::<16>()?));
        let result = (|| -> Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            crate::net::permissions::restrict_private(&temporary, false)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, self.dir.join(name))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.dir.join(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("remove LAN state"),
        }
    }
}
