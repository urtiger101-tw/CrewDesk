//! Packaged compatibility guard. It must remain independent of the CrewDesk library.
fn main() {
    eprintln!(
        "CrewDesk does not provide the original crew command. Use crewdesk-hub instead (crewdesk-cli is a 0.7 compatibility alias)."
    );
    std::process::exit(2);
}
