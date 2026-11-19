//! Local management commands; none restart the daemon or change the firewall.
use super::{server, setup};
use crate::cli_error::{usage, usage_bail, usage_ensure};
use anyhow::Result;

const ENABLE_EXAMPLE: &str =
    "e.g. crewdesk-hub lan enable --listen 192.168.1.20:7420 --allow-cidr 192.168.1.0/24";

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
    if !matches!(
        command,
        "enable" | "disable" | "pair" | "status" | "devices" | "revoke"
    ) {
        usage_bail!("unknown LAN command: {command}; use crewdesk-hub lan --help");
    }
    let dir = super::paths::lan_dir()?;
    match command {
        "enable" => {
            let mut listen: Option<std::net::SocketAddr> = None;
            let mut allow = Vec::new();
            let mut max_conns = None;
            let mut index = 1;
            while index < args.len() {
                let flag = &args[index];
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| usage(format!("LAN option needs a value; {ENABLE_EXAMPLE}")))?;
                match flag.as_str() {
                    "--listen" => {
                        usage_ensure!(listen.is_none(), "repeated --listen");
                        listen = Some(value.parse().map_err(|e| {
                            usage(format!("invalid --listen {value}: {e}; {ENABLE_EXAMPLE}"))
                        })?);
                    }
                    "--allow-cidr" => {
                        value.parse::<super::limits::Cidr>().map_err(|e| {
                            usage(format!(
                                "invalid --allow-cidr {value}: {e}; {ENABLE_EXAMPLE}"
                            ))
                        })?;
                        allow.push(value.clone());
                    }
                    "--max-conns" => {
                        usage_ensure!(max_conns.is_none(), "repeated --max-conns");
                        max_conns = Some(
                            value
                                .parse()
                                .map_err(|e| usage(format!("invalid --max-conns {value}: {e}")))?,
                        );
                    }
                    _ => usage_bail!("unknown LAN option {flag}; use crewdesk-hub lan --help"),
                }
                index += 2;
            }
            let listen = listen.ok_or_else(|| {
                usage(format!(
                    "lan enable requires --listen ADDR; {ENABLE_EXAMPLE}"
                ))
            })?;
            if listen.ip().is_unspecified() {
                usage_ensure!(
                    !allow.is_empty(),
                    "wildcard listen requires explicit --allow-cidr; keep access limited to trusted private networks; {ENABLE_EXAMPLE}"
                );
                eprintln!(
                    "Warning: this address listens on all interfaces; only allowed CIDRs may connect."
                );
            }
            let mut config = server::load_config(&dir)?;
            config.listen = listen;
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
            usage_ensure!(args.len() == 1, "usage: crewdesk-hub lan disable");
            setup::disable(&dir)?;
            println!("LAN disabled; active LAN connections close within one second.");
        }
        "pair" => {
            usage_ensure!(args.len() == 1, "usage: crewdesk-hub lan pair");
            let invite = setup::create_invite(&dir)?;
            // This is the one intentional human-facing disclosure of the code.
            println!(
                "Pairing code: {} (valid 5 min)\nHub fingerprint: {}\nHub: {}\nConnect: lan://{}\nPairing grants full local-user access, including remote command execution.",
                invite.code, invite.fingerprint, invite.hub_name, invite.listen
            );
        }
        "status" => {
            usage_ensure!(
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
            usage_ensure!(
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
            usage_ensure!(
                args.len() == 2,
                "usage: crewdesk-hub lan revoke DEVICE_ID|NAME"
            );
            let count = setup::revoke(&dir, &args[1])?;
            println!(
                "Revoked {count} device(s); their active connections close within one second."
            );
        }
        _ => usage_bail!("unknown LAN command: {command}; use crewdesk-hub lan --help"),
    }
    Ok(0)
}
