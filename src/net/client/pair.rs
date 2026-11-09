//! Explicit TOFU confirmation and exporter-bound pairing.
use super::verifier;
use crate::net::setup;
use crate::remote::store::Machine;
use anyhow::{Context, Result, bail};
use std::io::{BufRead, IsTerminal, Read, Write};

pub fn run(destination: &str, options: &[String]) -> Result<Machine> {
    let (_, display) = setup::parse_destination(destination)?;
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
    let control = super::RemoteControl::default();
    let result = setup::join(
        destination,
        pin.as_deref(),
        Some(&label),
        &control,
        |fingerprint| {
            if pin.is_none() {
                eprintln!("Hub fingerprint: {fingerprint}");
                eprint!(
                    "Compare the complete fingerprint on the hub screen. Does it match? [y/N] "
                );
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
            Ok(code)
        },
    );
    control.cancel();
    result
}
