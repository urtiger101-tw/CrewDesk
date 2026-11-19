//! Foreground JSON decisions, independent of the desktop and daemon.
use super::decision::{self, Config, Kind, Mode};
use anyhow::{Context, Result, bail, ensure};
use std::io::Read;
use std::path::Path;

pub const HELP: &str = "\
crewdesk-hub decision status [--config FILE]
crewdesk-hub decision examples
crewdesk-hub decision route|skills|retrieve|recall|remember|compress --input FILE|- [--config FILE] [--mode local|auto|luna]
    [--controller-model ID] [--controller-effort LEVEL]

JSON goes to stdout. Use --input - for stdin; --opt=value accepts option-like file names.
local (default): built-in rules, no runtime/package/key/network required.
auto: try the configured adapter, then use local rules on failure.
luna: require a successful configured adapter; report failures.
Memory and compression decisions are advisory; no stored memory or transcript is changed.
Only auto/luna may contact a network; local never launches the adapter.
The config is JSON {\"mode\":\"local\",\"command\":[],\"timeout_ms\":5000,\
\"controller_model\":\"gpt-6-luna\",\"controller_effort\":\"high\"}.
Controller models: gpt-6-luna (default), gpt-6.1-sol, gpt-6.1-terra, gpt-6-astra.
Controller efforts: low, medium, high (default), xhigh, max. These describe the optional
control model, never the worker effort reported in result.effort.
See docs/team/automation/luna-decision.md for all input/result fields and the optional Luna Core bridge.
See docs/team/automation/luna-high-control.md for the optional OpenAI Responses control model
(default gpt-6-luna, reasoning effort high) and its scripts/luna-responses-adapter.mjs adapter.
";

#[derive(Debug, PartialEq)]
struct Options {
    action: String,
    input: Option<String>,
    config: Option<String>,
    mode: Option<Mode>,
    controller_model: Option<String>,
    controller_effort: Option<String>,
}

fn parse(args: &[String]) -> Result<Option<Options>> {
    let Some(action) = args.first() else {
        return Ok(None);
    };
    if matches!(action.as_str(), "help" | "--help" | "-h") {
        ensure!(args.len() == 1, "unexpected arguments after help");
        return Ok(None);
    }
    ensure!(
        matches!(action.as_str(), "status" | "examples") || kind(action).is_some(),
        "unknown decision command: {action}\n{HELP}"
    );
    let mut options = Options {
        action: action.clone(),
        input: None,
        config: None,
        mode: None,
        controller_model: None,
        controller_effort: None,
    };
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if matches!(arg.as_str(), "--help" | "-h") {
            return Ok(None);
        }
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        ensure!(
            matches!(
                name,
                "--input" | "--config" | "--mode" | "--controller-model" | "--controller-effort"
            ),
            "unknown decision option: {name}"
        );
        let value = inline
            .or_else(|| args.next().map(String::as_str))
            .with_context(|| format!("{name} requires a value"))?;
        ensure!(!value.is_empty(), "{name} requires a nonempty value");
        match name {
            "--input" => {
                ensure!(options.input.is_none(), "duplicate --input");
                options.input = Some(value.to_owned());
            }
            "--config" => {
                ensure!(options.config.is_none(), "duplicate --config");
                options.config = Some(value.to_owned());
            }
            "--mode" => {
                ensure!(options.mode.is_none(), "duplicate --mode");
                options.mode = Some(match value {
                    "local" => Mode::Local,
                    "auto" => Mode::Auto,
                    "luna" => Mode::Luna,
                    _ => bail!("--mode must be local, auto or luna"),
                });
            }
            "--controller-model" => {
                ensure!(
                    options.controller_model.is_none(),
                    "duplicate --controller-model"
                );
                options.controller_model = Some(value.to_owned());
            }
            "--controller-effort" => {
                ensure!(
                    options.controller_effort.is_none(),
                    "duplicate --controller-effort"
                );
                options.controller_effort = Some(value.to_owned());
            }
            _ => unreachable!(),
        }
    }
    match action.as_str() {
        "status" => ensure!(options.input.is_none(), "status does not accept --input"),
        "examples" => ensure!(
            options.input.is_none()
                && options.config.is_none()
                && options.mode.is_none()
                && options.controller_model.is_none()
                && options.controller_effort.is_none(),
            "examples does not accept options"
        ),
        _ => ensure!(options.input.is_some(), "--input FILE|- is required"),
    }
    Ok(Some(options))
}

fn kind(action: &str) -> Option<Kind> {
    Some(match action {
        "route" => Kind::Route,
        "skills" => Kind::Skills,
        "retrieve" => Kind::Retrieve,
        "recall" | "memory_recall" => Kind::MemoryRecall,
        "remember" | "memory_write" => Kind::MemoryWrite,
        "compress" => Kind::Compress,
        _ => return None,
    })
}

pub fn run(args: &[String]) -> Result<()> {
    // Every parse failure is a client-side usage error (bad command, option or value).
    let Some(options) = parse(args).map_err(|e| crate::cli_error::usage(format!("{e:#}")))? else {
        println!("{HELP}");
        return Ok(());
    };
    if options.action == "examples" {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "route": {"task":"fix a test", "models":[{"id":"configured-model","local":true}]},
                "skills": {"task":"Rust tests", "catalog":[{"name":"rust-tests","description":"Rust testing","path":"skills/rust-tests/SKILL.md"}]},
                "retrieve": {"query":"router", "candidates":[{"id":"c1","source":"src/router.rs","startLine":1,"endLine":2,"text":"router fallback rules"}]},
                "recall": {"query":"test command", "memories":[{"id":"m1","type":"project","text":"Run cargo test for Rust tests"}]},
                "remember": {"observation":"Remember: this project uses Rust and Cargo", "source":"user", "memories":[]},
                "compress": {"window":1000,"segments":[{"id":"s1","role":"user","text":"Keep the goal","turn":1,"pinned":true}],"goal":"fix router"}
            }))?
        );
        return Ok(());
    }
    let mut config = if let Some(path) = options.config {
        serde_json::from_slice::<Config>(
            &std::fs::read(&path).with_context(|| format!("read decision config {path}"))?,
        )
        .context("invalid decision config")?
    } else {
        Config::default()
    };
    if let Some(mode) = options.mode {
        config.mode = mode;
    }
    if let Some(model) = options.controller_model {
        config.controller_model = model;
    }
    if let Some(effort) = options.controller_effort {
        config.controller_effort = effort;
    }
    decision::validate(&config)?;
    if options.action == "status" {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "mode": config.mode,
                "adapter_configured": !config.command.is_empty(),
                "adapter_probed": false,
                "local_available": true,
                "fallback_on_adapter_failure": config.mode == Mode::Auto,
                "operations": ["route","skills","retrieve","memory_recall","memory_write","compress"],
                "orchestrator_operations": ["orchestrator propose","orchestrator plan","orchestrator run","orchestrator status"],
                "advisory_only": true,
                // Selection of the optional OpenAI Responses control model. Reported from
                // configuration knowledge only: no request is made and no key is read.
                "controller_model": config.controller_model,
                "controller_effort": config.controller_effort,
                "controller_default_model": decision::CONTROLLER_MODEL,
                "controller_default_effort": decision::CONTROLLER_EFFORT,
                "controller_model_is_default":
                    config.controller_model == decision::CONTROLLER_MODEL,
                "controller_effort_is_default":
                    config.controller_effort == decision::CONTROLLER_EFFORT,
                "controller_models": decision::CONTROLLER_MODELS,
                "controller_efforts": decision::CONTROLLER_EFFORTS,
                "controller_endpoint": decision::CONTROLLER_ENDPOINT,
                "controller_probed": false,
                "worker_effort_field": "result.effort"
            }))?
        );
        return Ok(());
    }
    let input_path = options.input.as_deref().unwrap();
    let mut bytes = Vec::new();
    if input_path == "-" {
        std::io::stdin().read_to_end(&mut bytes)?;
    } else {
        bytes = std::fs::read(Path::new(input_path)).context("read decision input")?;
    }
    let input = serde_json::from_slice(&bytes).context("decision input must be JSON")?;
    let result = decision::decide(
        &config,
        kind(&options.action).unwrap(),
        input,
        &std::env::current_dir()?,
    )?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_values_can_be_help_and_duplicates_are_rejected() {
        let options = parse(&["route", "--input", "--help", "--mode=local"].map(str::to_owned))
            .unwrap()
            .unwrap();
        assert_eq!(options.input.as_deref(), Some("--help"));
        for args in [
            vec!["route", "--input", "a", "--input", "b"],
            vec!["route", "--input", "a", "--mode", "local", "--mode", "auto"],
            vec!["status", "--input", "a"],
            vec!["route", "--mode", "free"],
            vec!["route"],
            vec!["examples", "--config", "a"],
            vec!["route", "--input", "a", "--unknown", "b"],
        ] {
            assert!(parse(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err());
        }
        assert!(
            parse(&["route", "--help"].map(str::to_owned))
                .unwrap()
                .is_none()
        );
    }
}
