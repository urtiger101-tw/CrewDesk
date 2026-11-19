//! Local profile management. Output deliberately exposes environment keys only.
use super::{AgentProfile, Source};
use crate::cli_error::{usage, usage_bail, usage_ensure};
use anyhow::{Result, anyhow, bail, ensure};

const ADD_EXAMPLE: &str =
    "e.g. crewdesk-hub profile add codex-work --command codex --env CODEX_HOME=C:/codex-work";
use std::collections::BTreeMap;

pub const HELP: &str = "crewdesk-hub profile add NAME --command CMD [--arg A]... [--env K=V]... [--cwd DIR] [--description TEXT] [--force]\ncrewdesk-hub profile list [--json]\ncrewdesk-hub profile remove NAME\n\nPrefer tool-specific isolated directories such as CODEX_HOME over putting API keys in profiles.";

pub fn run(args: &[String]) -> Result<i32> {
    let Some(command) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return Ok(0);
    };
    if matches!(command, "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(0);
    }
    if !matches!(command, "list" | "add" | "remove") {
        usage_bail!("unknown profile command: {command}; use crewdesk-hub profile --help");
    }
    match command {
        "list" => usage_ensure!(
            args.len() == 1 || args.len() == 2 && args[1] == "--json",
            "profile list accepts only --json; usage: crewdesk-hub profile list [--json]"
        ),
        "remove" => usage_ensure!(
            args.len() == 2,
            "profile remove requires NAME; usage: crewdesk-hub profile remove NAME"
        ),
        _ => {}
    }
    let config_path = crate::config::config_path().map_err(|e| anyhow!(e.message))?;
    let cfg = if config_path.exists() {
        crate::config::Config::load_from(&config_path).map_err(|e| anyhow!(e))?
    } else {
        crate::config::Config::default()
    };
    let path = super::managed_path().map_err(|e| anyhow!(e.message))?;
    match command {
        "list" => {
            usage_ensure!(
                args.len() == 1 || args.len() == 2 && args[1] == "--json",
                "profile list accepts only --json; usage: crewdesk-hub profile list [--json]"
            );
            let loaded = super::load_all_at(&cfg, &path).map_err(|e| anyhow!(e.message))?;
            let rows: Vec<_> = loaded.iter().map(|loaded| {
                let p = &loaded.profile;
                serde_json::json!({"name":p.name,"command":p.command,"args":p.args,"cwd":p.cwd,"description":p.description,"source":loaded.source,"env":p.env.keys().collect::<Vec<_>>()})
            }).collect();
            if args.len() == 2 {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({"profiles":rows}))?
                );
            } else {
                for row in rows {
                    println!("{}", serde_json::to_string_pretty(&row)?);
                }
            }
        }
        "add" => {
            let name = args
                .get(1)
                .ok_or_else(|| usage(format!("profile add requires NAME; {ADD_EXAMPLE}")))?
                .clone();
            let mut profile = AgentProfile {
                name,
                command: String::new(),
                args: Vec::new(),
                env: BTreeMap::new(),
                cwd: None,
                description: String::new(),
            };
            let mut force = false;
            let mut seen = std::collections::HashSet::new();
            let mut index = 2;
            while index < args.len() {
                let flag = args[index].as_str();
                if flag == "--force" {
                    usage_ensure!(!force, "repeated --force");
                    force = true;
                    index += 1;
                    continue;
                }
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| usage(format!("{flag} requires a value; {ADD_EXAMPLE}")))?;
                if !matches!(flag, "--arg" | "--env") {
                    usage_ensure!(seen.insert(flag), "repeated profile option: {flag}");
                }
                match flag {
                    "--command" => profile.command = value.clone(),
                    "--arg" => profile.args.push(value.clone()),
                    "--env" => {
                        let (key, value) = value.split_once('=').ok_or_else(|| {
                            usage(format!("--env requires KEY=VALUE; {ADD_EXAMPLE}"))
                        })?;
                        usage_ensure!(
                            !profile.env.contains_key(key),
                            "duplicate environment key: {key}"
                        );
                        profile.env.insert(key.into(), value.into());
                    }
                    "--cwd" => profile.cwd = Some(value.clone()),
                    "--description" => profile.description = value.clone(),
                    _ => usage_bail!(
                        "unknown profile option: {flag}; use crewdesk-hub profile --help"
                    ),
                }
                index += 2;
            }
            profile
                .validate()
                .map_err(|e| usage(format!("{}; {ADD_EXAMPLE}", e.message)))?;
            ensure!(
                !cfg.profiles.iter().any(|p| p.name == profile.name),
                "profile name exists in config.toml; edit config.toml"
            );
            super::edit_managed_at(&cfg, &path, |profiles| {
                if let Some(existing) = profiles.iter_mut().find(|p| p.name == profile.name) {
                    if !force {
                        return Err(crate::api::ApiError::invalid(
                            "profile already exists; use --force",
                        ));
                    }
                    *existing = profile.clone();
                } else {
                    profiles.push(profile.clone());
                }
                Ok(())
            })
            .map_err(|e| anyhow!(e.message))?;
            let executable = std::path::Path::new(&profile.command);
            let found = executable.is_file()
                || std::env::var_os("PATH").is_some_and(|paths| {
                    std::env::split_paths(&paths).any(|dir| {
                        dir.join(executable).is_file()
                            || cfg!(windows)
                                && ["exe", "cmd", "bat", "com"].iter().any(|ext| {
                                    dir.join(format!("{}.{ext}", profile.command)).is_file()
                                })
                    })
                });
            if !found {
                eprintln!(
                    "Warning: command was not found in PATH; it may be a shell alias or available on another hub."
                );
            }
            println!(
                "Added profile {}. Prefer isolated tool directories over API keys in env.",
                profile.name
            );
        }
        "remove" => {
            usage_ensure!(
                args.len() == 2,
                "profile remove requires NAME; usage: crewdesk-hub profile remove NAME"
            );
            let name = &args[1];
            if cfg.profiles.iter().any(|p| p.name == *name) {
                bail!("profile comes from config.toml; edit config.toml");
            }
            let loaded = super::load_all_at(&cfg, &path).map_err(|e| anyhow!(e.message))?;
            ensure!(
                loaded
                    .iter()
                    .any(|p| p.source == Source::Managed && p.profile.name == *name),
                "profile not found"
            );
            super::edit_managed_at(&cfg, &path, |profiles| {
                profiles.retain(|p| p.name != *name);
                Ok(())
            })
            .map_err(|e| anyhow!(e.message))?;
            println!("Removed profile {name}.");
        }
        _ => usage_bail!("unknown profile command: {command}; use crewdesk-hub profile --help"),
    }
    Ok(0)
}
