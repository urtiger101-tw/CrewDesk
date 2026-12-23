#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    // Before anything else can panic. With arguments this binary is the CLI.
    if std::env::args_os().len() > 1 {
        crew::crash::install_cli();
    } else {
        crew::crash::install("desktop");
    }
    // Both entry points use the same CLI, daemon and endpoint selection. A command
    // passed to the desktop executable must not silently open an unrelated GUI.
    if std::env::args_os().len() > 1 {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
            use windows_sys::Win32::System::Console::{
                ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
                STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
            };
            let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                .map(|kind| (kind, GetStdHandle(kind)));
            // Attach interactive console output without replacing inherited pipes
            // used by agents, JSON callers or shell redirection.
            if handles[1..]
                .iter()
                .any(|(_, handle)| handle.is_null() || *handle == INVALID_HANDLE_VALUE)
                && AttachConsole(ATTACH_PARENT_PROCESS) != 0
            {
                for (kind, handle) in handles {
                    if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                        SetStdHandle(kind, handle);
                    }
                }
            }
        }
        crew::run();
        return;
    }
    #[cfg(windows)]
    {
        use crew::desktop_lifecycle::{Instance, show_error};
        match Instance::acquire() {
            Ok(Instance::Activated) => {}
            Ok(Instance::Primary(instance)) => {
                if let Err(error) = crew::desktop_run(instance) {
                    show_error(&error.to_string());
                    std::process::exit(1);
                }
            }
            Err(error) => {
                show_error(&error.to_string());
                std::process::exit(1);
            }
        }
    }
    #[cfg(not(windows))]
    {
        // The AcmeUI shell is portable; non-Windows builds open the same shell without the
        // Windows single-instance guard.
        if let Err(error) = crew::desktop_run() {
            eprintln!("crewdesk: {error}");
            std::process::exit(1);
        }
    }
}
