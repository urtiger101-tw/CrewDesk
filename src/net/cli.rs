//! Local management commands; none restart the daemon or change the firewall.
use super::{server, setup};
use anyhow::{Context, Result, bail, ensure};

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
            let identity = setup::enable(&dir, &config)?;
            println!(
                "LAN enabled: {}\nHub fingerprint: {}",
                config.listen, identity.fingerprint
            );
            println!(
                "Pairing grants full access as this hub's local user. Run crewdesk-hub lan pair to authorize a device."
            );
            #[cfg(windows)]
            println!(
                "Run manually as administrator if needed:\nnetsh {}",
                setup::firewall_arguments(config.listen.port())?
            );
        }
        "disable" => {
            ensure!(args.len() == 1, "usage: crewdesk-hub lan disable");
            setup::disable(&dir)?;
            println!("LAN disabled; active LAN connections close within one second.");
        }
        "pair" => {
            ensure!(args.len() == 1, "usage: crewdesk-hub lan pair");
            let invite = setup::create_invite(&dir)?;
            // This is the one intentional human-facing disclosure of the code.
            println!(
                "Pairing code: {} (valid 5 min)\nHub fingerprint: {}\nHub: {}\nConnect: lan://{}\nPairing grants full local-user access, including remote command execution.",
                invite.code, invite.fingerprint, invite.hub_name, invite.listen
            );
        }
        "status" => {
            ensure!(
                args.len() == 1 || (args.len() == 2 && args[1] == "--json"),
                "usage: crewdesk-hub lan status [--json]"
            );
            let snapshot = setup::status(&dir)?;
            let config = snapshot.config;
            let connected = snapshot.connected;
            let status = serde_json::json!({"enabled":config.enabled,"listen":config.listen.to_string(),"fingerprint":snapshot.fingerprint,"connected":connected,"devices":snapshot.devices.len(),"pairing_active":snapshot.pairing_active});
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
            let records: Vec<_> = setup::list_devices(&dir)?
                .into_iter()
                .map(|record| {
                    serde_json::json!({
                        "device_id": record.device_id,
                        "name": record.name,
                        "created": record.created,
                        "last_seen": record.last_seen,
                        "last_ip": record.last_ip,
                    })
                })
                .collect();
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
            let count = setup::revoke(&dir, &args[1])?;
            println!(
                "Revoked {count} device(s); their active connections close within one second."
            );
        }
        _ => bail!("unknown LAN command; use crewdesk-hub lan --help"),
    }
    Ok(0)
}
