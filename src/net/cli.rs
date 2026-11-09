//! Local management commands; none restart the daemon or change the firewall.
use super::{devices, pairing, proto, server, tls};
use anyhow::{Context, Result, bail, ensure};
use rustls::pki_types::{CertificateDer, pem::PemObject};
use serde::Deserialize;

pub const HELP: &str = "crewdesk-hub lan enable --listen ADDR [--allow-cidr CIDR]... [--max-conns N]\ncrewdesk-hub lan disable\ncrewdesk-hub lan status [--json]\ncrewdesk-hub lan pair\ncrewdesk-hub lan devices [--json]\ncrewdesk-hub lan revoke DEVICE_ID|NAME\n\nPairing grants the device full local-user access, including running commands.\nLAN is disabled by default. Firewall changes are manual.";

pub fn run(args: &[String]) -> Result<i32> {
    let Some(command) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return Ok(0);
    };
    if matches!(command, "--help" | "-h" | "help") {
        println!("{HELP}");
        return Ok(0);
    }
    let dir = super::paths::lan_dir()?;
    let mut config = server::load_config(&dir)?;
    match command {
        "enable" => {
            let mut listen = None;
            let mut allow = Vec::new();
            let mut max_conns = None;
            let mut index = 1;
            while index < args.len() {
                let flag = &args[index];
                let value = args.get(index + 1).context("LAN option needs a value")?;
                match flag.as_str() {
                    "--listen" => {
                        ensure!(listen.is_none(), "repeated --listen");
                        listen = Some(value.parse()?);
                    }
                    "--allow-cidr" => {
                        value.parse::<super::limits::Cidr>()?;
                        allow.push(value.clone());
                    }
                    "--max-conns" => {
                        ensure!(max_conns.is_none(), "repeated --max-conns");
                        max_conns = Some(value.parse()?);
                    }
                    _ => bail!("unknown LAN option; use crewdesk-hub lan --help"),
                }
                index += 2;
            }
            config.listen = listen.context("lan enable requires --listen ADDR")?;
            if config.listen.ip().is_unspecified() {
                ensure!(
                    !allow.is_empty(),
                    "wildcard listen requires explicit --allow-cidr; keep access limited to trusted private networks"
                );
                eprintln!(
                    "Warning: this address listens on all interfaces; only allowed CIDRs may connect."
                );
            }
            if !allow.is_empty() {
                config.allow_cidrs = allow;
            }
            if let Some(max_conns) = max_conns {
                config.max_conns = max_conns;
            }
            config.enabled = true;
            config.validate()?;
            super::permissions::ensure_lan_dir(&dir)
                .map_err(|error| anyhow::anyhow!("LAN storage permissions: {error}"))?;
            super::permissions::restrict_private(&dir, true)?;
            let identity = tls::ensure_identity_at(&dir, config.listen)?;
            server::save_config(&dir, &config)?;
            drop(crate::client::connect(true, crate::client::lang())?);
            println!(
                "LAN enabled: {}\nHub fingerprint: {}",
                config.listen, identity.fingerprint
            );
            println!(
                "Pairing grants full access as this hub's local user. Run crewdesk-hub lan pair to authorize a device."
            );
            #[cfg(windows)]
            let executable = {
                let executable = crate::brand::cli_executable()?.display().to_string();
                if let Some(unc) = executable.strip_prefix(r"\\?\UNC\") {
                    format!(r"\\{unc}")
                } else {
                    executable
                        .strip_prefix(r"\\?\")
                        .unwrap_or(&executable)
                        .to_owned()
                }
            };
            #[cfg(windows)]
            println!(
                "Run manually as administrator if needed:\nnetsh advfirewall firewall add rule name=\"CrewDesk Hub\" dir=in action=allow program=\"{}\" profile=private protocol=TCP localport={}",
                executable,
                config.listen.port()
            );
        }
        "disable" => {
            ensure!(args.len() == 1, "usage: crewdesk-hub lan disable");
            config.enabled = false;
            server::save_config(&dir, &config)?;
            println!("LAN disabled; active LAN connections close within one second.");
        }
        "pair" => {
            ensure!(args.len() == 1, "usage: crewdesk-hub lan pair");
            ensure!(config.enabled, "enable LAN before pairing a device");
            let identity = tls::ensure_identity_at(&dir, config.listen)?;
            let pairing = pairing::create_at(&dir, server::now())?;
            let hub_name = std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "CrewDesk Hub".into());
            // This is the one intentional human-facing disclosure of the code.
            println!(
                "Pairing code: {} (valid 5 min)\nHub fingerprint: {}\nHub: {}\nConnect: lan://{}\nPairing grants full local-user access, including remote command execution.",
                pairing.code, identity.fingerprint, hub_name, config.listen
            );
        }
        "status" => {
            ensure!(
                args.len() == 1 || (args.len() == 2 && args[1] == "--json"),
                "usage: crewdesk-hub lan status [--json]"
            );
            let fingerprint = match std::fs::read(dir.join("cert.pem")) {
                Ok(pem) => Some(proto::fingerprint(
                    &CertificateDer::from_pem_slice(&pem).context("invalid hub certificate")?,
                )),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            #[derive(Deserialize)]
            struct Runtime {
                pid: u32,
                connected: usize,
            }
            let connected = match std::fs::read(dir.join("runtime.json")) {
                Ok(bytes) => {
                    let runtime: Runtime =
                        serde_json::from_slice(&bytes).context("invalid LAN runtime status")?;
                    #[cfg(windows)]
                    let alive = crate::process_tree::capture(runtime.pid).is_some();
                    #[cfg(unix)]
                    // SAFETY: signal zero only queries the recorded process; it sends no signal.
                    let alive = unsafe { libc::kill(runtime.pid as libc::pid_t, 0) == 0 };
                    if config.enabled && alive {
                        runtime.connected
                    } else {
                        0
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
                Err(e) => return Err(e.into()),
            };
            let status = serde_json::json!({"enabled":config.enabled,"listen":config.listen.to_string(),"fingerprint":fingerprint,"connected":connected,"devices":devices::list_at(&dir)?.len(),"pairing_active":pairing::active_at(&dir,server::now())?});
            if args.len() == 2 {
                println!("{status}");
            } else {
                println!(
                    "LAN: {}\nListen: {}\nHub fingerprint: {}\nConnected: {}\nDevices: {}\nPairing active: {}",
                    config.enabled,
                    config.listen,
                    status["fingerprint"].as_str().unwrap_or("not created"),
                    connected,
                    status["devices"],
                    status["pairing_active"]
                );
            }
        }
        "devices" => {
            ensure!(
                args.len() == 1 || (args.len() == 2 && args[1] == "--json"),
                "usage: crewdesk-hub lan devices [--json]"
            );
            let records: Vec<_> = devices::list_at(&dir)?.into_iter().map(|record| serde_json::json!({"device_id":record.device_id,"name":record.name,"created":record.created,"last_seen":record.last_seen,"last_ip":record.last_ip})).collect();
            if args.len() == 2 {
                println!("{}", serde_json::json!({"devices":records}));
            } else {
                for record in records {
                    println!(
                        "{}  {}  last seen {} from {}",
                        record["device_id"].as_str().unwrap_or_default(),
                        record["name"].as_str().unwrap_or_default(),
                        record["last_seen"],
                        record["last_ip"].as_str().unwrap_or_default()
                    );
                }
            }
        }
        "revoke" => {
            ensure!(
                args.len() == 2,
                "usage: crewdesk-hub lan revoke DEVICE_ID|NAME"
            );
            let count = devices::revoke_at(&dir, &args[1])?;
            ensure!(count > 0, "LAN device not found");
            println!(
                "Revoked {count} device(s); their active connections close within one second."
            );
        }
        _ => bail!("unknown LAN command; use crewdesk-hub lan --help"),
    }
    Ok(0)
}
