//! The taskbar side of `attention_flash`: what the host reports to it, and the two window
//! calls it needs.
use super::*;
use crate::desktop_acme::attention_flash::Watched;

/// The window calls, replaceable in tests.
#[derive(Clone, Copy)]
pub(super) struct Taskbar {
    pub minimized: fn() -> bool,
    /// Start (`true`) or stop flashing the taskbar button.
    pub flash: fn(bool),
}

impl Default for Taskbar {
    fn default() -> Self {
        Self {
            minimized: window::minimized,
            flash: window::flash,
        }
    }
}

impl Host {
    /// Flash the taskbar button when an agent newly waits for the user while they are
    /// somewhere else. Changes nothing on screen.
    pub(super) fn sync_attention_flash(&mut self, now: Instant) {
        let state = &self.app.state;
        let frame = state
            .frame
            .as_deref()
            .filter(|_| state.connection == ConnectionState::Connected);
        let scope = frame.map(|f| (state.active_hub.as_str(), f.daemon_epoch.as_str()));
        let mut samples = Vec::new();
        // Running subagents keep a visible pane Working; the raw state of its tab must not
        // then report it as Done.
        let mut lifted = None;
        for row in &state.agents {
            let (effective, ..) = layout::agent_state(state, row);
            if effective != row.state {
                lifted = Some(row.tab_id);
            }
            samples.push((Watched::Pane(row.pane_id), effective));
        }
        if let Some(frame) = frame {
            samples.extend(
                frame
                    .tabs
                    .iter()
                    .filter(|tab| Some(tab.tab_id) != lifted)
                    .map(|tab| {
                        let state = tab.state.unwrap_or(PaneState::Idle);
                        (Watched::Tab(tab.tab_id), state)
                    }),
            );
        }
        let focused = self.app.window_focused;
        let minimized = self.taskbar.minimized;
        if self
            .attention_flash
            .observe(scope, samples, || focused && !minimized(), now)
        {
            (self.taskbar.flash)(true);
        }
    }

    /// The window got focus. A minimised window that claims it is still out of sight.
    pub(super) fn stop_attention_flash(&mut self) {
        if !(self.taskbar.minimized)() && self.attention_flash.stop() {
            (self.taskbar.flash)(false);
        }
    }
}

#[cfg(windows)]
mod window {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, FLASHW_STOP, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
        GW_OWNER, GetWindow, IsIconic, IsWindowVisible,
    };
    use windows_sys::core::BOOL;

    /// The shell window: the visible, unowned top-level window of the calling (UI) thread.
    fn shell_window() -> Option<HWND> {
        unsafe extern "system" fn pick(hwnd: HWND, found: LPARAM) -> BOOL {
            // SAFETY: `hwnd` comes from the enumeration; `found` is the `HWND` local below,
            // which outlives the call.
            unsafe {
                if IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
                    *(found as *mut HWND) = hwnd;
                    return 0;
                }
            }
            1
        }
        let mut found: HWND = std::ptr::null_mut();
        // SAFETY: the callback only writes through the pointer to `found` during this call.
        unsafe {
            EnumThreadWindows(GetCurrentThreadId(), Some(pick), &raw mut found as LPARAM);
        }
        (!found.is_null()).then_some(found)
    }

    pub(super) fn minimized() -> bool {
        // SAFETY: the handle was just enumerated on this thread.
        shell_window().is_some_and(|hwnd| unsafe { IsIconic(hwnd) } != 0)
    }

    /// Flash the taskbar button until the window comes to the foreground, or stop.
    pub(super) fn flash(on: bool) {
        let Some(hwnd) = shell_window() else {
            return;
        };
        let info = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: if on {
                FLASHW_TRAY | FLASHW_TIMERNOFG
            } else {
                FLASHW_STOP
            },
            uCount: 0,
            dwTimeout: 0,
        };
        // SAFETY: `info` is a complete, correctly sized FLASHWINFO for a live window.
        unsafe { FlashWindowEx(&info) };
    }
}

#[cfg(not(windows))]
mod window {
    pub(super) fn minimized() -> bool {
        false
    }

    pub(super) fn flash(_: bool) {}
}
