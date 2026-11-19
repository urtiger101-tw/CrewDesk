//! LAN dialogs and their background jobs. The UI owns only display state; disk, network
//! and elevated firewall work never run on the window thread.
use super::canvas::{ButtonKind, UiAction};
use super::chrome::{ChromeButton, pick};
use super::dialogs::{DialogPart, Tone};
use super::host::Remote;
pub(super) use super::model::editable_field;
use super::model::{Dialog, RenameField};
use crate::net::client::RemoteControl;
use crate::net::setup::{self, Invite, Status};
use anyhow::{Result, ensure};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Status,
    /// Internal read-only refresh, never a busy user operation.
    Poll,
    Enable,
    Disable,
    Invite,
    Copy,
    Revoke(String),
    /// Move the device list by one page (-1 previous, 1 next); pure display state.
    Page(i8),
    Join,
    #[cfg(windows)]
    Firewall,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HubDialog {
    pub status: Option<Status>,
    pub invite: Option<Invite>,
    pub busy: bool,
    pub message: String,
    pub error: bool,
    pub scroll: f32,
    /// Zero-based page of the paired-device list.
    pub page: usize,
}

/// Devices shown per page; keeps the dialog inside a 720x440 window.
const DEVICE_PAGE: usize = 5;

fn page_count(devices: usize) -> usize {
    devices.div_ceil(DEVICE_PAGE).max(1)
}

#[derive(Clone, Default, PartialEq)]
pub struct MachinesDialog {
    pub field: RenameField,
    pub busy: bool,
    pub message: String,
    pub error: bool,
}

impl std::fmt::Debug for MachinesDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MachinesDialog")
            .field("field", &"[redacted]")
            .field("busy", &self.busy)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

enum Request {
    Hub(Action),
    Join(String),
}

enum Outcome {
    Hub(Box<Status>, Option<Invite>, String),
    Joined,
}

/// A fresh receiver per operation prevents a closed/reopened dialog from accepting a
/// result from its predecessor. Dropping it also drops any queued connection secret.
#[derive(Default)]
pub(super) struct Jobs {
    pending: Option<Receiver<std::result::Result<Outcome, String>>>,
    control: Option<RemoteControl>,
    refreshed: Option<Instant>,
    polling: bool,
}

impl Jobs {
    pub fn close(&mut self) {
        self.pending = None;
        if let Some(control) = self.control.take() {
            control.cancel();
        }
        self.refreshed = None;
        self.polling = false;
    }

    pub fn start(&mut self, dialog: &mut Dialog, action: Action, remote: Remote, zh: bool) {
        if let Action::Page(delta) = action {
            if let Dialog::Lan(state) = dialog {
                let pages = state
                    .status
                    .as_ref()
                    .map_or(1, |s| page_count(s.devices.len()));
                state.page = state
                    .page
                    .saturating_add_signed(delta as isize)
                    .min(pages - 1);
            }
            return;
        }
        let polling = action == Action::Poll;
        if self.pending.is_some() && (!self.polling || polling) {
            return;
        }
        let Some(request) = prepare(dialog, action) else {
            return;
        };
        // User actions supersede read-only polls; their late results must not win.
        self.close();
        self.polling = polling;
        let (tx, rx) = channel();
        let control = RemoteControl::default();
        let worker_control = control.clone();
        let spawned = std::thread::Builder::new()
            .name("crewdesk-lan-setup".into())
            .spawn(move || {
                let result = execute(request, &worker_control, zh);
                worker_control.cancel();
                let _ = tx.send(result);
                remote.wake();
            });
        match spawned {
            Ok(_) => {
                self.pending = Some(rx);
                self.control = Some(control);
            }
            Err(_) if !polling => fail(
                dialog,
                pick(
                    zh,
                    "Cannot start the LAN task. Try again.",
                    "無法啟動區網作業，請重試。",
                )
                .into(),
            ),
            Err(_) => self.polling = false,
        }
    }

    /// Returns (repaint, refresh hubs). A late result is never applied to another dialog.
    pub fn poll(&mut self, dialog: &mut Dialog, zh: bool) -> (bool, bool) {
        let Some(rx) = &self.pending else {
            return (false, false);
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return (false, false),
            Err(TryRecvError::Disconnected) => Err(pick(
                zh,
                "The LAN task stopped. Try again.",
                "區網作業已停止，請重試。",
            )
            .into()),
        };
        self.pending = None;
        if let Some(control) = self.control.take() {
            control.cancel();
        }
        self.refreshed = Some(Instant::now());
        let joined = apply(dialog, result, zh, self.polling);
        self.polling = false;
        (true, joined)
    }

    pub fn tick(&mut self, dialog: &mut Dialog, remote: Remote, zh: bool) -> bool {
        let Dialog::Lan(state) = dialog else {
            return false;
        };
        let expired = state
            .invite
            .as_ref()
            .is_some_and(|invite| invite.expires_unix <= crate::net::server::now());
        if expired {
            state.invite = None;
        }
        if !state.busy
            && self.pending.is_none()
            && self
                .refreshed
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            self.start(dialog, Action::Poll, remote, zh);
            return true;
        }
        expired
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.close();
    }
}

fn prepare(dialog: &mut Dialog, action: Action) -> Option<Request> {
    match dialog {
        Dialog::Machines(state) if !state.busy && action == Action::Join => {
            if state.field.text.trim().is_empty() || !state.field.preedit.is_empty() {
                return None;
            }
            state.busy = true;
            state.message.clear();
            state.error = false;
            Some(Request::Join(state.field.text.clone()))
        }
        Dialog::Lan(state) if !state.busy => {
            let enabled = state.status.as_ref().is_some_and(|s| s.config.enabled);
            let allowed = match &action {
                Action::Status | Action::Poll => true,
                Action::Enable => state.status.is_some() && !enabled,
                Action::Disable | Action::Invite => enabled,
                Action::Revoke(id) => {
                    enabled
                        && state
                            .status
                            .as_ref()
                            .is_some_and(|s| s.devices.iter().any(|device| device.device_id == *id))
                }
                #[cfg(windows)]
                Action::Firewall => enabled,
                Action::Copy | Action::Join | Action::Page(_) => false,
            };
            if !allowed {
                return None;
            }
            if matches!(action, Action::Invite | Action::Disable) {
                state.invite = None;
            }
            if action != Action::Poll {
                state.message.clear();
                state.error = false;
            }
            state.busy = action != Action::Poll;
            Some(Request::Hub(action))
        }
        _ => None,
    }
}

fn execute(
    request: Request,
    control: &RemoteControl,
    zh: bool,
) -> std::result::Result<Outcome, String> {
    match request {
        Request::Join(text) => {
            let invite = setup::parse_invite(&text).map_err(|_| {
                pick(
                    zh,
                    "Invalid connection code. Paste the entire string from the hub.",
                    "連線碼格式錯誤，請貼上主機提供的完整字串。",
                )
                .to_owned()
            })?;
            // Parsing keeps only the fields needed for pairing; release the complete
            // clipboard string before any blocking network or storage operation.
            drop(text);
            let join = || -> Result<()> {
                let path = crate::remote::store::path()?;
                let catalog = crate::remote::store::load(&path)?;
                ensure!(
                    catalog.machines.len() < crate::remote::store::MAX_MACHINES,
                    "machine catalog is full"
                );
                join_and_save(&path, control, |control| {
                    setup::join(
                        &invite.destination,
                        Some(&invite.fingerprint),
                        None,
                        control,
                        |_| Ok(invite.code),
                    )
                })
            };
            // Never display the underlying error: peer data or malformed input may contain
            // a secret. Classification produces fixed, friendly, bilingual messages.
            join().map_err(|error| join_error(&error, zh))?;
            Ok(Outcome::Joined)
        }
        Request::Hub(action) => {
            let work = || -> Result<Outcome> {
                let dir = crate::net::paths::lan_dir()?;
                let mut invite = None;
                let message = match action {
                    Action::Status | Action::Poll => "",
                    Action::Enable => {
                        setup::enable_auto(&dir)?;
                        pick(zh, "LAN access enabled.", "已啟用區網連線。")
                    }
                    Action::Disable => {
                        setup::disable(&dir)?;
                        pick(
                            zh,
                            "LAN disabled; connections close within 1 second.",
                            "已停用區網，連線將於一秒內關閉。",
                        )
                    }
                    Action::Invite => {
                        invite = Some(setup::create_invite(&dir)?);
                        ""
                    }
                    Action::Revoke(id) => {
                        setup::revoke(&dir, &id)?;
                        pick(
                            zh,
                            "Device revoked; connections close within 1 second.",
                            "已撤銷裝置，連線將於一秒內關閉。",
                        )
                    }
                    #[cfg(windows)]
                    Action::Firewall => {
                        let config = crate::net::server::load_config(&dir)?;
                        ensure!(config.enabled, "LAN is disabled");
                        firewall::open(config.listen.port())?;
                        pick(
                            zh,
                            "Private-network firewall rule added.",
                            "已新增私人網路防火牆規則。",
                        )
                    }
                    Action::Copy | Action::Join | Action::Page(_) => {
                        anyhow::bail!("Invalid LAN operation")
                    }
                };
                Ok(Outcome::Hub(
                    Box::new(setup::status(&dir)?),
                    invite,
                    message.into(),
                ))
            };
            work().map_err(|error| hub_error(&error, zh))
        }
    }
}

fn join_and_save(
    path: &std::path::Path,
    control: &RemoteControl,
    pair: impl FnOnce(&RemoteControl) -> Result<crate::remote::store::Machine>,
) -> Result<()> {
    let machine = pair(control)?;
    // Pairing returns only after credentials are written. Finish the catalog commit
    // even if closing the dialog cancelled the transport during that write.
    crate::remote::save_lan_machine(path, machine, true)?;
    Ok(())
}

#[path = "lan_errors.rs"]
mod errors;
use errors::{hub_error, join_error};

fn fail(dialog: &mut Dialog, message: String) {
    match dialog {
        Dialog::Lan(state) => {
            state.busy = false;
            state.error = true;
            state.message = message;
        }
        Dialog::Machines(state) => {
            state.busy = false;
            state.error = true;
            state.message = message;
        }
        _ => {}
    }
}

fn apply(
    dialog: &mut Dialog,
    result: std::result::Result<Outcome, String>,
    zh: bool,
    polling: bool,
) -> bool {
    match (dialog, result) {
        (Dialog::Lan(state), Ok(Outcome::Hub(status, invite, message))) => {
            if !status.config.enabled || !status.pairing_active {
                state.invite = None;
            }
            state.page = state.page.min(page_count(status.devices.len()) - 1);
            state.status = Some(*status);
            if invite.is_some() {
                state.invite = invite;
                state.scroll = 0.0;
            }
            if !polling {
                if !message.is_empty() || state.error {
                    state.message = message;
                }
                state.error = false;
            }
            state.busy = false;
        }
        (Dialog::Machines(state), Ok(Outcome::Joined)) if !polling => {
            state.field = RenameField::default();
            state.busy = false;
            state.error = false;
            state.message = pick(zh, "Connected. Machine saved.", "連線成功，已儲存機器。").into();
            return true;
        }
        (dialog, Err(message)) if !polling => fail(dialog, message),
        _ => {}
    }
    false
}

pub(super) fn copy_invite(
    dialog: &mut Dialog,
    clipboard: Option<&acme_platform::Clipboard>,
    zh: bool,
) {
    let Dialog::Lan(state) = dialog else {
        return;
    };
    if state.busy {
        return;
    }
    state.message.clear();
    state.error = false;
    let Some(invite) = &state.invite else {
        return;
    };
    if invite.expires_unix <= crate::net::server::now() {
        state.invite = None;
        return;
    }
    let copied = clipboard.is_some_and(|c| c.set_text(&invite.connection_string()).is_ok());
    state.error = !copied;
    state.message = if copied {
        pick(zh, "Connection code copied.", "已複製連線碼。")
    } else {
        pick(zh, "Cannot copy to the clipboard.", "無法複製至剪貼簿。")
    }
    .into();
}

fn button(
    zh: bool,
    en: &'static str,
    chinese: &'static str,
    action: Action,
    busy: bool,
) -> ChromeButton {
    ChromeButton::new(
        pick(zh, en, chinese),
        ButtonKind::Ghost,
        if busy {
            UiAction::Swallow
        } else {
            UiAction::Lan(action)
        },
    )
}

fn message_parts(parts: &mut Vec<DialogPart>, busy: bool, message: &str, error: bool, zh: bool) {
    if busy {
        parts.push(DialogPart::Line(
            pick(zh, "Working…", "處理中…").into(),
            Tone::Muted,
        ));
    }
    let tone = if error { Tone::Danger } else { Tone::Muted };
    for source in message.lines().filter(|line| !line.is_empty()) {
        let mut line = String::new();
        let mut width = 0;
        for c in source.chars() {
            let advance = if c.is_ascii() { 1 } else { 2 };
            if width + advance > 52 {
                parts.push(DialogPart::Line(std::mem::take(&mut line), tone));
                width = 0;
            }
            line.push(c);
            width += advance;
        }
        if !line.is_empty() {
            parts.push(DialogPart::Line(line, tone));
        }
    }
}

pub(super) fn hub_parts(zh: bool, state: &HubDialog) -> Vec<DialogPart> {
    let mut parts = vec![DialogPart::Line(
        pick(zh, "LAN access", "區網連線").into(),
        Tone::Title,
    )];
    if let Some(status) = &state.status {
        if status.config.enabled {
            parts.push(DialogPart::Line(
                format!(
                    "{} · {}: {}",
                    status.config.listen,
                    pick(zh, "Connected", "已連線"),
                    status.connected
                ),
                Tone::Muted,
            ));
            parts.push(DialogPart::Buttons(vec![
                button(
                    zh,
                    "Create connection code",
                    "建立連線碼",
                    Action::Invite,
                    state.busy,
                ),
                button(zh, "Disable", "停用", Action::Disable, state.busy),
            ]));
            if let Some(invite) = &state.invite {
                parts.push(DialogPart::Invite(invite.clone()));
                parts.push(DialogPart::Line(
                    pick(
                        zh,
                        "Expires in 5 minutes · grants full access.",
                        "五分鐘後過期，授予完整存取權。",
                    )
                    .into(),
                    Tone::Danger,
                ));
                parts.push(DialogPart::Buttons(vec![button(
                    zh,
                    "Copy",
                    "複製",
                    Action::Copy,
                    state.busy,
                )]));
            }
            let total = status.devices.len();
            let page = state.page.min(page_count(total) - 1);
            let start = page * DEVICE_PAGE;
            for device in status.devices.iter().skip(start).take(DEVICE_PAGE) {
                parts.push(DialogPart::Device(
                    device.name.clone(),
                    button(
                        zh,
                        "Revoke",
                        "撤銷",
                        Action::Revoke(device.device_id.clone()),
                        state.busy,
                    ),
                ));
            }
            if total > DEVICE_PAGE {
                let end = (start + DEVICE_PAGE).min(total);
                parts.push(DialogPart::Line(
                    format!(
                        "{} {}–{} / {}",
                        pick(zh, "Showing", "顯示"),
                        start + 1,
                        end,
                        total
                    ),
                    Tone::Muted,
                ));
                parts.push(DialogPart::Buttons(vec![
                    button(
                        zh,
                        "Prev",
                        "上一頁",
                        Action::Page(-1),
                        state.busy || page == 0,
                    ),
                    button(
                        zh,
                        "Next",
                        "下一頁",
                        Action::Page(1),
                        state.busy || end == total,
                    ),
                ]));
            }
        } else {
            parts.push(DialogPart::Line(
                pick(
                    zh,
                    "Paired PCs can run commands as you.",
                    "配對電腦可用您的身分執行命令。",
                )
                .into(),
                Tone::Danger,
            ));
            parts.push(DialogPart::Buttons(vec![button(
                zh,
                "Enable",
                "啟用",
                Action::Enable,
                state.busy,
            )]));
        }
    }
    message_parts(&mut parts, state.busy, &state.message, state.error, zh);
    let mut footer = Vec::new();
    #[cfg(windows)]
    if state.status.as_ref().is_some_and(|s| s.config.enabled) {
        footer.push(button(
            zh,
            "Open firewall",
            "開啟防火牆",
            Action::Firewall,
            state.busy,
        ));
    }
    footer.push(button(
        zh,
        "Refresh",
        "重新整理",
        Action::Status,
        state.busy,
    ));
    footer.push(ChromeButton::new(
        pick(zh, "Close", "關閉"),
        ButtonKind::Ghost,
        UiAction::CloseDialog,
    ));
    parts.push(DialogPart::Buttons(footer));
    parts
}

pub(super) fn machines_parts(zh: bool, state: &MachinesDialog) -> Vec<DialogPart> {
    let mut parts = vec![
        DialogPart::Line(pick(zh, "Add machine", "新增機器").into(), Tone::Title),
        DialogPart::Line(
            pick(
                zh,
                "Paste the hub's LAN connection code:",
                "貼上主機提供的區網連線碼：",
            )
            .into(),
            Tone::Body,
        ),
        DialogPart::Field(state.field.clone()),
        DialogPart::Line(
            pick(
                zh,
                "SSH: crewdesk-hub machine add HOST",
                "SSH：crewdesk-hub machine add HOST",
            )
            .into(),
            Tone::Muted,
        ),
    ];
    message_parts(&mut parts, state.busy, &state.message, state.error, zh);
    parts.push(DialogPart::Buttons(vec![
        ChromeButton::new(
            pick(zh, "Close", "關閉"),
            ButtonKind::Ghost,
            UiAction::CloseDialog,
        ),
        button(zh, "Connect", "連線", Action::Join, state.busy),
    ]));
    parts
}

#[cfg(windows)]
mod firewall {
    use anyhow::{Result, bail, ensure};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_CANCELLED, GetLastError, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

    // ShellExecuteExW's SDK ABI. windows-sys gates its struct on both UI_Shell and
    // System_Registry; a private FFI declaration avoids adding two unrelated features.
    // https://learn.microsoft.com/windows/win32/api/shellapi/ns-shellapi-shellexecuteinfow
    #[repr(C)]
    #[cfg_attr(target_arch = "x86", repr(packed(1)))]
    struct ShellExecuteInfo {
        cb_size: u32,
        mask: u32,
        hwnd: *mut std::ffi::c_void,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
        instance: *mut std::ffi::c_void,
        id_list: *mut std::ffi::c_void,
        class: *const u16,
        class_key: *mut std::ffi::c_void,
        hot_key: u32,
        icon_or_monitor: HANDLE,
        process: HANDLE,
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut std::ffi::c_void, flags: u32) -> i32;
        fn CoUninitialize();
    }

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: constructed only after successful initialization on this thread.
            unsafe { CoUninitialize() };
        }
    }

    struct Process(HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: this guard owns the non-null handle returned by ShellExecuteExW.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub fn open(port: u16) -> Result<()> {
        let args = crate::net::setup::firewall_arguments(port)?;
        // SAFETY: initialize a fresh background thread's COM apartment (STA, no OLE1 DDE).
        let initialized = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2 | 0x4) };
        ensure!(initialized >= 0, "Cannot initialize the firewall task");
        let _apartment = Apartment;
        let mut system = vec![0u16; 32768];
        // SAFETY: buffer is writable for the supplied number of UTF-16 units.
        let length = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
        ensure!(
            length != 0 && (length as usize) < system.len(),
            "Cannot locate System32 netsh"
        );
        system.truncate(length as usize);
        system.extend("\\netsh.exe".encode_utf16());
        system.push(0);
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let parameters: Vec<u16> = args.encode_utf16().chain(Some(0)).collect();
        // SAFETY: all-zero pointers and flags are valid initial values for this SDK struct.
        let mut info: ShellExecuteInfo = unsafe { std::mem::zeroed() };
        info.cb_size = std::mem::size_of::<ShellExecuteInfo>() as u32;
        // SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI.
        // Security/UAC prompts are explicitly not suppressed by FLAG_NO_UI.
        info.mask = 0x40 | 0x100 | 0x400;
        info.verb = verb.as_ptr();
        info.file = system.as_ptr();
        info.parameters = parameters.as_ptr();
        info.show = 0; // SW_HIDE: do not flash a netsh console.
        // SAFETY: ABI matches the SDK; strings remain alive until this synchronous call returns.
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            // SAFETY: read this thread's error immediately after the failed call.
            let error = unsafe { GetLastError() };
            if error == ERROR_CANCELLED {
                bail!("Firewall permission request cancelled");
            }
            bail!("Cannot open firewall (Windows error {error})");
        }
        ensure!(
            !info.process.is_null(),
            "Firewall task returned no process handle"
        );
        let process = Process(info.process);
        // SAFETY: the process handle is valid for waiting and remains owned by the guard.
        let wait = unsafe { WaitForSingleObject(process.0, 60_000) };
        ensure!(
            wait == WAIT_OBJECT_0,
            "Firewall task did not finish within one minute"
        );
        let mut code = 0;
        // SAFETY: process handle is valid and `code` is writable.
        ensure!(
            unsafe { GetExitCodeProcess(process.0, &mut code) } != 0,
            "Cannot read firewall task result"
        );
        ensure!(
            code == 0,
            "Firewall rule was not added (netsh exit code {code})"
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "lan_join_tests.rs"]
mod join_tests;
#[cfg(test)]
#[path = "lan_tests.rs"]
mod tests;

#[cfg(test)]
mod paging_tests {
    use super::*;
    use crate::net::setup::Device;

    fn dialog(devices: usize, page: usize) -> HubDialog {
        HubDialog {
            status: Some(Status {
                config: crate::net::server::LanConfig {
                    enabled: true,
                    ..Default::default()
                },
                fingerprint: None,
                connected: 0,
                devices: (0..devices)
                    .map(|i| Device {
                        device_id: format!("device-{i}"),
                        name: format!("PC {i}"),
                        created: 0,
                        last_seen: 0,
                        last_ip: "192.168.1.2".into(),
                    })
                    .collect(),
                pairing_active: false,
            }),
            page,
            ..Default::default()
        }
    }

    fn revoke_ids(state: &HubDialog) -> Vec<String> {
        hub_parts(false, state)
            .into_iter()
            .filter_map(|part| match part {
                DialogPart::Device(_, button) => match button.action {
                    UiAction::Lan(Action::Revoke(id)) => Some(id),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_device_is_reachable_and_pages_stay_bounded() {
        let mut seen = Vec::new();
        for page in 0..page_count(12) {
            let state = dialog(12, page);
            let ids = revoke_ids(&state);
            assert!(ids.len() <= DEVICE_PAGE);
            assert!(hub_parts(false, &state).len() <= 16);
            seen.extend(ids);
        }
        let expected: Vec<String> = (0..12).map(|i| format!("device-{i}")).collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn page_clamps_after_revoke_and_on_navigation() {
        let state = dialog(11, 2);
        assert_eq!(revoke_ids(&state), ["device-10"]);
        let mut shrunk = dialog(10, 0).status.unwrap();
        shrunk.config.enabled = true;
        let mut d = Dialog::Lan(state.clone());
        apply(
            &mut d,
            Ok(Outcome::Hub(Box::new(shrunk), None, String::new())),
            false,
            false,
        );
        let Dialog::Lan(s) = &d else { unreachable!() };
        assert_eq!(s.page, 1);
        assert_eq!(revoke_ids(s).len(), 5);
        // Navigation never leaves the valid range.
        let mut jobs = Jobs::default();
        let mut d = Dialog::Lan(dialog(12, 0));
        for _ in 0..5 {
            jobs.start(&mut d, Action::Page(1), Remote::default(), false);
        }
        let Dialog::Lan(s) = &d else { unreachable!() };
        assert_eq!(s.page, 2);
        jobs.start(&mut d, Action::Page(-1), Remote::default(), false);
        let Dialog::Lan(s) = &d else { unreachable!() };
        assert_eq!(s.page, 1);
    }
}
