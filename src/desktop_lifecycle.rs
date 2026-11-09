//! CrewDesk-only activation. No Crew daemon, process enumeration, or window lookup.
use sha2::{Digest, Sha256};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{io, ptr, thread, time::Duration};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::Security::{
    GetLengthSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetCurrentProcess, INFINITE, OpenEventW,
    OpenProcessToken, SetEvent, WaitForMultipleObjects,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

/// Initial client bounds are constrained to the work area of the monitor under
/// the pointer.
pub fn initial_window_bounds() -> io::Result<([f32; 2], [f32; 2])> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
        SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    // Only this thread's context changes, and it is restored before returning.
    // SAFETY: the constant is a valid thread DPI context; the returned context is restored below.
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if previous.is_null() {
        return Err(io::Error::last_os_error());
    }
    let result = (|| {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: point is a valid writable POINT.
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: point is initialized and the flag is a valid monitor selection mode.
        let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: monitor is non-null and info has a correct size and writable storage.
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
        // SAFETY: monitor is valid and both DPI output pointers are writable.
        let result =
            unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        if result < 0 || dpi_x == 0 || dpi_y == 0 {
            return Err(io::Error::other(format!(
                "cannot obtain monitor DPI ({result:#x})"
            )));
        }
        let work = [
            info.rcWork.left,
            info.rcWork.top,
            info.rcWork.right,
            info.rcWork.bottom,
        ];
        frameless_bounds(work, dpi_x)
            .ok_or_else(|| io::Error::other("monitor has no usable work area"))
    })();
    // SAFETY: previous is the non-null context returned by the earlier call on this thread.
    unsafe {
        SetThreadDpiAwarenessContext(previous);
    }
    result
}

/// Default client size in logical pixels, before the work area limits it.
const DEFAULT_CLIENT: [f32; 2] = [1280.0, 768.0];

/// Client position and size, in logical pixels, of a frameless window centred in `work`
/// (`[left, top, right, bottom]` in device pixels) at `dpi`. Frameless means the outer
/// rectangle is the client rectangle, so no frame or caption is subtracted. `None` when the
/// work area is empty.
fn frameless_bounds(work: [i32; 4], dpi: u32) -> Option<([f32; 2], [f32; 2])> {
    let (work_w, work_h) = (work[2] - work[0], work[3] - work[1]);
    if dpi == 0 || work_w <= 0 || work_h <= 0 {
        return None;
    }
    let scale = dpi as f32 / 96.0;
    let size = [
        DEFAULT_CLIENT[0].min(work_w as f32 / scale),
        DEFAULT_CLIENT[1].min(work_h as f32 / scale),
    ];
    let position = [
        (work[0] as f32 + (work_w as f32 - size[0] * scale).max(0.0) / 2.0) / scale,
        (work[1] as f32 + (work_h as f32 - size[1] * scale).max(0.0) / 2.0) / scale,
    ];
    Some((position, size))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn handle(raw: windows_sys::Win32::Foundation::HANDLE) -> io::Result<OwnedHandle> {
    if raw.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: a successful Windows handle-creating API returned this owned handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
    }
}
fn user_key() -> io::Result<String> {
    let mut raw = ptr::null_mut();
    // SAFETY: output points to a valid HANDLE; process pseudo-handle is valid.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = handle(raw)?;
    let mut needed = 0;
    // SAFETY: the first call only obtains the required buffer size.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
    // SAFETY: buffer is aligned and at least the requested size; token is owned and live.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful TokenUser query writes a TOKEN_USER and a valid SID within the buffer.
    let sid = unsafe { (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    // SAFETY: the successful token query returned a SID valid for the lifetime of buffer.
    let len = unsafe { GetLengthSid(sid) } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetLengthSid reports the length of the valid SID in the still-live token buffer.
    let bytes = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), len) };
    Ok(instance_key(
        bytes,
        crate::brand::env_os("SOCKET").as_deref(),
    ))
}

/// One desktop per user and daemon endpoint. Without an explicit `CREWDESK_SOCKET` the
/// key is the SID digest alone (unchanged); a separate endpoint is a separate workspace,
/// so it gets its own window instead of raising the default one.
fn instance_key(sid: &[u8], socket: Option<&std::ffi::OsStr>) -> String {
    let mut digest = Sha256::new();
    digest.update(sid);
    if let Some(socket) = socket.filter(|s| !s.is_empty()) {
        digest.update(b"|socket|");
        digest.update(socket.to_string_lossy().as_bytes());
    }
    format!("{:x}", digest.finalize())
}

pub enum Instance {
    Primary(PrimaryInstance),
    Activated,
}
pub struct PrimaryInstance {
    _mutex: OwnedHandle,
    event: Arc<OwnedHandle>,
    stop: Arc<OwnedHandle>,
    worker: Option<thread::JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}
impl Instance {
    pub fn acquire() -> io::Result<Self> {
        let key = user_key()?;
        // Local namespace confines the objects to this Windows session; the SID digest scopes the user.
        let mutex_name = wide(&format!("Local\\CrewDesk-Desktop-v1-{key}-mutex"));
        let event_name = wide(&format!("Local\\CrewDesk-Desktop-v1-{key}-activate"));
        // SAFETY: the name is null-terminated, and null attributes request defaults.
        let raw = unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: reads this thread's last-error value immediately after CreateMutexW.
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let mutex = handle(raw)?;
        if already_exists {
            for attempt in 0..50 {
                // SAFETY: the event name is null-terminated and access flags are valid.
                let raw_event = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr()) };
                if !raw_event.is_null() {
                    let event = handle(raw_event)?;
                    // SAFETY: event is a live owned event handle with modify permission.
                    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    return Ok(Self::Activated);
                }
                if attempt < 49 {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            return Err(io::Error::other(
                "the existing CrewDesk activation endpoint is unavailable",
            ));
        }
        // SAFETY: the name is null-terminated and null attributes request defaults.
        let raw_event = unsafe { CreateEventW(ptr::null(), 0, 0, event_name.as_ptr()) };
        if raw_event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: reads this thread's last-error value immediately after CreateEventW.
        let event_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let event = handle(raw_event)?;
        if event_exists {
            return Err(io::Error::other(
                "CrewDesk activation endpoint already exists without its owner",
            ));
        }
        // SAFETY: a null name creates an unnamed event; null attributes request defaults.
        let stop = handle(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })?;
        Ok(Self::Primary(PrimaryInstance {
            _mutex: mutex,
            event: Arc::new(event),
            stop: Arc::new(stop),
            worker: None,
            failed: Arc::new(AtomicBool::new(false)),
        }))
    }
}
impl PrimaryInstance {
    /// Watch for activation requests from later launches and call `activate` for each.
    pub fn start(&mut self, activate: Arc<dyn Fn() + Send + Sync>) -> io::Result<()> {
        let event = Arc::clone(&self.event);
        let stop = Arc::clone(&self.stop);
        let failed = Arc::clone(&self.failed);
        self.worker = Some(
            thread::Builder::new()
                .name("crewdesk-activation".into())
                .spawn(move || {
                    let handles = [stop.as_raw_handle(), event.as_raw_handle()];
                    loop {
                        // SAFETY: both handles are held alive by Arcs for the duration of the wait.
                        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
                            WAIT_OBJECT_0 => break,
                            n if n == WAIT_OBJECT_0 + 1 => {
                                activate();
                            }
                            _ => {
                                failed.store(true, Ordering::Release);
                                break;
                            }
                        }
                    }
                })?,
        );
        Ok(())
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}
impl Drop for PrimaryInstance {
    fn drop(&mut self) {
        // SAFETY: stop remains an owned live event until after the worker has joined.
        unsafe {
            SetEvent(self.stop.as_raw_handle());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
pub fn show_error(error: &str) {
    let message = wide(&format!(
        "CrewDesk could not start or activate safely:\n{error}"
    ));
    let caption = wide("CrewDesk");
    // SAFETY: both strings are null-terminated and remain live through the call.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod instance_key_tests {
    use super::*;

    #[test]
    fn default_key_is_the_sid_digest_and_a_socket_separates_instances() {
        let sid = b"sid-bytes";
        let plain = format!("{:x}", Sha256::digest(sid));
        assert_eq!(
            instance_key(sid, None),
            plain,
            "unchanged without CREWDESK_SOCKET"
        );
        assert_eq!(instance_key(sid, Some(std::ffi::OsStr::new(""))), plain);
        let a = instance_key(sid, Some(std::ffi::OsStr::new("crewdesk-a")));
        let b = instance_key(sid, Some(std::ffi::OsStr::new("crewdesk-b")));
        assert_ne!(a, plain);
        assert_ne!(a, b);
    }
}

#[cfg(test)]
mod frameless_bounds_tests {
    use super::*;

    #[test]
    fn a_roomy_work_area_gets_the_default_size_centred_with_no_frame_deducted() {
        // 1920x1080 at 100%: 1280x768 centred, and the outer size is the client size.
        let (position, size) = frameless_bounds([0, 0, 1920, 1080], 96).unwrap();
        assert_eq!(size, [1280.0, 768.0]);
        assert_eq!(position, [320.0, 156.0]);
    }

    #[test]
    fn a_work_area_smaller_than_the_default_is_used_in_full() {
        // A 1280x720 work area (the 768 default less a taskbar): the client may fill it. A
        // frame-deducting formula (8 px sides, 31 px caption) would give 1264x673 here.
        let (position, size) = frameless_bounds([0, 0, 1280, 720], 96).unwrap();
        assert_eq!(size, [1280.0, 720.0]);
        assert_eq!(position, [0.0, 0.0]);
    }

    #[test]
    fn a_high_dpi_work_area_is_limited_in_logical_pixels() {
        // 150% scale: 1920x1000 device px is 1280x666.67 logical.
        let (_, size) = frameless_bounds([0, 0, 1920, 1000], 144).unwrap();
        assert_eq!(size[0], 1280.0);
        assert!((size[1] - 1000.0 / 1.5).abs() < 1e-3, "{size:?}");
    }

    #[test]
    fn an_empty_or_unknown_work_area_is_rejected() {
        assert_eq!(frameless_bounds([0, 0, 0, 0], 96), None);
        assert_eq!(frameless_bounds([10, 10, 5, 50], 96), None);
        assert_eq!(frameless_bounds([0, 0, 1280, 768], 0), None);
    }
}
