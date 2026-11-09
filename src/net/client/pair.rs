//! Explicit TOFU confirmation and exporter-bound pairing.
use super::{LanEndpoint, Machine, MachineKind, RemoteControl, hello, open, store, verifier};
use anyhow::{Context, Result, bail};
use std::io::{BufRead, IsTerminal, Read, Write};

pub fn run(destination: &str, options: &[String]) -> Result<Machine> {
    let address = destination
        .strip_prefix("lan://")
        .context("LAN target must use lan://HOST:PORT")?;
    let (host, port) = if let Some(bracketed) = address.strip_prefix('[') {
        let (host, rest) = bracketed
            .split_once(']')
            .context("invalid bracketed LAN address")?;
        (
            host,
            rest.strip_prefix(':').context("LAN target needs a port")?,
        )
    } else {
        let (host, port) = address
            .rsplit_once(':')
            .context("LAN target needs HOST:PORT")?;
        if host.contains(':') {
            bail!("IPv6 LAN addresses must be bracketed");
        }
        (host, port)
    };
    crate::remote::store::validate_host(host)?;
    let port: u16 = port.parse().context("LAN port must be 1..65535")?;
    if port == 0 {
        bail!("LAN port must be 1..65535");
    }
    let display = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut label = display.clone();
    let mut code = None;
    let mut pin = None;
    let mut seen = std::collections::BTreeSet::new();
    for chunk in options.chunks(2) {
        let option = chunk[0].as_str();
        if !seen.insert(option) {
            bail!("repeated option: {option}");
        }
        let value = chunk
            .get(1)
            .with_context(|| format!("missing value for {option}"))?;
        match option {
            "--label" => label = value.clone(),
            "--code" => code = Some(value.clone()),
            "--fingerprint" => {
                verifier::parse_fingerprint(value)?;
                pin = Some(value.clone());
            }
            _ => bail!("unknown LAN machine add option: {option}"),
        }
    }
    crate::remote::store::validate_label(&label)?;
    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if pin.is_none() && !interactive {
        bail!("noninteractive LAN pairing requires --fingerprint sha256:...");
    }
    if code.is_none() && !interactive {
        bail!("noninteractive LAN pairing requires --code - (read from stdin)");
    }
    let catalog = crate::remote::store::load(&crate::remote::store::path()?)?;
    if catalog.machines.len() >= crate::remote::store::MAX_MACHINES
        || catalog.machines.iter().any(|m| m.label == label)
    {
        bail!("machine label already exists or catalog is full");
    }
    let endpoint = LanEndpoint {
        host: host.into(),
        port,
        hub_id: String::new(),
    };
    let control = RemoteControl::default();
    let result = (|| -> Result<Machine> {
        let mut connection = open(
            &endpoint,
            pin.as_deref(),
            super::super::proto::HANDSHAKE_TIMEOUT,
            &control,
        )?;
        if pin.is_none() {
            eprintln!("Hub fingerprint: {}", connection.fingerprint);
            eprint!("Compare the complete fingerprint on the hub screen. Does it match? [y/N] ");
            std::io::stderr().flush()?;
            let mut answer = String::new();
            std::io::stdin().lock().take(128).read_line(&mut answer)?;
            if !matches!(answer.trim(), "y" | "Y" | "yes" | "YES") {
                bail!("LAN pairing cancelled; fingerprint was not confirmed");
            }
        }
        let mut code = code.clone().unwrap_or_else(|| "-".into());
        if code == "-" {
            if interactive {
                eprint!("Pairing code: ");
                std::io::stderr().flush()?;
            }
            code.clear();
            std::io::stdin().lock().take(128).read_line(&mut code)?;
            code = code.trim().to_owned();
        }
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            bail!("pairing code must contain six digits");
        }
        let device_name = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok()
            .filter(|s| super::super::devices::valid_name(s))
            .unwrap_or_else(|| "CrewDesk".into());
        let exporter = connection.reader.exporter(b"crewdesk-pair")?;
        let proof = super::super::pairing::proof(&code, &exporter, &device_name);
        let reply = hello(
            &mut connection,
            super::super::proto::Auth::Pair { device_name, proof },
            None,
        )?;
        let super::super::proto::HelloResult::Accepted {
            issued: Some(issued),
        } = reply.result
        else {
            bail!("pairing response did not issue credentials");
        };
        let machine = Machine {
            id: "m1".into(),
            label,
            destination: display,
            binary: String::new(),
            socket: None,
            ssh_config: None,
            enabled: true,
            kind: MachineKind::Lan,
            lan: Some(LanEndpoint {
                hub_id: reply.hub_id.clone(),
                ..endpoint
            }),
        };
        machine.validate()?;
        store::save_at(
            &super::super::paths::lan_dir()?,
            &reply.hub_id,
            store::Credentials {
                fingerprint: connection.fingerprint,
                device_id: issued.device_id,
                token: issued.token,
            },
        )?;
        Ok(machine)
    })();
    control.cancel();
    result
}
