//! Private Windows PE fixture. It never invokes a shell or contacts an agent.
use std::{ffi::OsStr, fs, os::windows::ffi::OsStrExt, path::PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var_os("RESUME_PROBE_ROOT").unwrap());
    let mut values = vec![std::env::current_dir().unwrap().into_os_string()];
    values.extend(std::env::args_os().skip(1));
    values.push(std::env::var_os("CREW_SOCKET").unwrap_or_default());
    values.push(std::env::var_os("CREWDESK_SOCKET").unwrap_or_default());
    values.push(std::env::var_os("CREWDESK_HOME").unwrap_or_default());
    values.push(std::env::var_os("TMUXLIKE_SOCKET").unwrap_or_default());
    values.push(std::env::var_os("CREW_STATE").unwrap_or_default());
    let mut data = Vec::new();
    data.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for value in values {
        let utf16: Vec<u16> = OsStr::new(&value).encode_wide().collect();
        data.extend_from_slice(&(utf16.len() as u32).to_le_bytes());
        for unit in utf16 {
            data.extend_from_slice(&unit.to_le_bytes());
        }
    }
    let stem = format!("probe-{}", std::process::id());
    let pending = root.join(format!("{stem}.partial"));
    fs::write(&pending, data).unwrap();
    fs::rename(pending, root.join(format!("{stem}.done"))).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !root.join("release").exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
