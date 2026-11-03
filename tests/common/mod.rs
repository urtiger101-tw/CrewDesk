use std::path::Path;
use std::process::Command;

/// KnownFolder APIs do not honor a child APPDATA override. Every integration fixture uses
/// the product's explicit private root and discards inherited product controls first.
pub fn command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_crewdesk-cli"));
    for (key, _) in std::env::vars_os() {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        if ["CREW", "CREWDESK", "TMUXLIKE"].iter().any(|prefix| {
            upper == *prefix
                || upper
                    .strip_prefix(*prefix)
                    .is_some_and(|tail| tail.starts_with('_'))
        }) {
            command.env_remove(key);
        }
    }
    command.env("CREWDESK_HOME", root);
    command
}
