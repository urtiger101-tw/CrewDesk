#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    {
        use crew::desktop_lifecycle::{Instance, show_error};
        match Instance::acquire() {
            Ok(Instance::Activated) => {}
            Ok(Instance::Primary(instance)) => {
                if let Err(error) = crew::desktop_bevy_run(instance) {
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
        // Non-Windows builds open the Bevy shell without the
        // Windows single-instance guard.
        if let Err(error) = crew::desktop_bevy_run() {
            eprintln!("crewdesk-bevy: {error}");
            std::process::exit(1);
        }
    }
}
