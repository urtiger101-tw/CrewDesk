//! Packaged compatibility guard. It must remain independent of the CrewDesk library.
fn main() {
    eprintln!("CrewDesk does not provide the original crew command. Use crewdesk-cli instead.");
    std::process::exit(2);
}
