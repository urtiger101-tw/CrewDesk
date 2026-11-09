//! On-disk layout of the LAN transport. Everything lives under `<CREWDESK_HOME>/lan`.

use std::path::PathBuf;

/// Directory that holds `hub-id`, `lan.toml`, `cert.pem`, `key.pem`, `devices.json`,
/// `pairing.json` and (on the client side) `client.json`.
pub fn lan_dir() -> anyhow::Result<PathBuf> {
    Ok(crate::brand::paths()?.home.join("lan"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_dir_is_a_lan_folder_under_the_crewdesk_home() {
        let dir = lan_dir().expect("brand paths resolve in tests");
        assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("lan"));
        let home = &crate::brand::paths().expect("brand paths").home;
        assert_eq!(dir.parent(), Some(home.as_path()));
    }
}
