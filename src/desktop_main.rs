#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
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
        eprintln!(
            "The CrewDesk desktop is currently supported on Windows. Use crewdesk-cli on this platform."
        );
        std::process::exit(1);
    }
}
