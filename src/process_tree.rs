use std::fmt;

/// Process identity is private: only the PID and basename may be exposed externally.
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub(crate) pid: u32,
    pub(crate) created: u64,
    image: Box<[u16]>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// Full image path, for local checks only (never exposed externally).
    #[allow(dead_code)] // also compiled into integration tests that do not use it
    pub(crate) fn image_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(String::from_utf16_lossy(&self.image))
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn fixture(pid: u32, created: u64, image: &str) -> Identity {
    Identity {
        pid,
        created,
        image: image.encode_utf16().collect::<Vec<_>>().into_boxed_slice(),
    }
}

#[cfg(windows)]
fn from_handle(pid: u32, handle: windows_sys::Win32::Foundation::HANDLE) -> Option<Identity> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetProcessTimes, QueryFullProcessImageNameW};
    // SAFETY: FILETIME consists of integer fields, for which all-zero is valid.
    let mut created: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: FILETIME consists of integer fields, for which all-zero is valid.
    let mut exited: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: FILETIME consists of integer fields, for which all-zero is valid.
    let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: FILETIME consists of integer fields, for which all-zero is valid.
    let mut user: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: handle is borrowed from a live owned handle with query rights; all four outputs are writable FILETIMEs.
    if unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let mut image = vec![0u16; 32768];
    let mut len = image.len() as u32;
    // SAFETY: handle remains live with query rights; image has len writable UTF-16 slots and len is writable.
    if unsafe { QueryFullProcessImageNameW(handle, 0, image.as_mut_ptr(), &mut len) } == 0
        || len == 0
    {
        return None;
    }
    image.truncate(len as usize);
    Some(Identity {
        pid,
        created: ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64,
        image: image.into_boxed_slice(),
    })
}

#[cfg(windows)]
pub(crate) struct Handle(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Handle uniquely owns one non-null OpenProcess handle and closes it exactly once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
pub(crate) fn pin(pid: u32) -> Option<(Identity, Handle)> {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: OpenProcess accepts a PID and requests query rights without inheriting the returned handle.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let handle = Handle(handle);
    let identity = from_handle(pid, handle.0)?;
    Some((identity, handle))
}

#[cfg(windows)]
pub(crate) fn capture(pid: u32) -> Option<Identity> {
    let (identity, _handle) = pin(pid)?;
    Some(identity)
}

#[cfg(not(windows))]
pub(crate) fn capture(_pid: u32) -> Option<Identity> {
    None
}

/// Re-open with query and termination rights and compare on that very handle.
#[cfg(windows)]
pub(crate) fn terminate(identity: &Identity) -> std::io::Result<()> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
    };
    // SAFETY: OpenProcess accepts a PID and requests query and terminate rights on a non-inheritable handle.
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            0,
            identity.pid,
        )
    };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let handle = Handle(handle);
    if from_handle(identity.pid, handle.0).as_ref() != Some(identity) {
        return Err(std::io::Error::other("process identity missing or changed"));
    }
    // SAFETY: this is the same live owned handle whose identity was just verified, opened with terminate rights.
    if unsafe { TerminateProcess(handle.0, 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
