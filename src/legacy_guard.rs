//! Packaged compatibility guard. It must remain independent of the CrewDesk library.
fn main() {
    eprintln!(
        "CrewDesk does not provide the original crew command. Use crewdesk-hub instead (crewdesk-cli is a legacy alias of crewdesk-hub with no version promise)."
    );
    std::process::exit(2);
}
