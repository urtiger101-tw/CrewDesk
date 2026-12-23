/// Append a line to $CREWDESK_LOG (if set). Used to diagnose the detached server.
#[macro_export]
macro_rules! log {
    ($($t:tt)*) => {{
        $crate::logging::write(format_args!($($t)*));
    }};
}

pub mod account;
mod agent_detection;
mod agent_inject;
mod agent_protocol_cli;
mod agent_session;
mod api;
mod attention;
pub mod automation;
mod brand;
mod bridge;
mod cli_error;
mod cli_tty;
mod client;
mod clipboard;
mod collab;
mod commands;
mod completions;
mod config;
mod copy;
pub mod crash;
#[cfg(feature = "desktop")]
mod desktop_acme;
#[cfg(feature = "desktop")]
mod desktop_backend;
#[cfg(feature = "desktop")]
mod desktop_hubs;
#[cfg(feature = "desktop")]
mod desktop_index_worker;
#[cfg(all(windows, feature = "desktop"))]
pub mod desktop_lifecycle;
#[cfg(feature = "desktop")]
pub mod desktop_model;
pub use crewdesk_proto::desktop_protocol;
mod claude_compact;
#[cfg(test)]
mod desktop_protocol_wire_tests;
#[cfg(test)]
mod desktop_reflow_tests;
pub mod desktop_sessions;
#[cfg(test)]
mod desktop_snapshot_budget;
mod doctor;
mod events;
mod guard;
mod i18n;
pub mod image_preview;
mod inbox;
mod input;
mod integrations;
mod ipc;
mod keys;
mod layout;
mod logging;
mod managed_toml;
mod mcp;
mod metadata;
pub mod net;
#[cfg(windows)]
mod pane_utf8;
mod persist;
mod plugins;
mod ports;
mod process_path;
mod process_tree;
pub mod profile;
#[cfg(test)]
mod property_tests;
mod proto;
mod remote;
mod render;
mod schema_cli;
mod semantic;
mod server;
mod status_cli;
// Shared with the crewdesk-shim binary; some helpers are used only there.
#[allow(dead_code)]
mod shim_core;
mod subagent;
mod subagent_launch;
mod theme;
mod workspace;
mod worktree;

use i18n::tr;
use proto::Command;

/// Open the AcmeUI-Native desktop shell. On Windows `instance` is the single-instance guard;
/// a second launch raises this window through it.
#[cfg(feature = "desktop")]
pub fn desktop_run(
    #[cfg(windows)] mut instance: desktop_lifecycle::PrimaryInstance,
) -> anyhow::Result<()> {
    let paths = brand::paths()?;
    std::fs::create_dir_all(&paths.home)?;
    config::ensure_desktop_profile(&paths.config)?;
    let backend = desktop_backend::Backend::new()?;
    let backend = desktop_hubs::HubSet::with_local(backend);
    let zh = i18n::Lang::detect() == Some(i18n::Lang::ZhTw);
    {
        #[allow(unused_mut)]
        let mut shell = desktop_acme::Shell::new(Box::new(backend), zh)?;
        #[cfg(windows)]
        {
            let (position, size) = desktop_lifecycle::initial_window_bounds()?;
            shell.set_bounds(position, size);
            instance.start(shell.activator())?;
        }
        shell.run()
    }
}

fn flag(args: &[String], f: &str) -> Option<String> {
    args.iter()
        .position(|a| a == f)
        .and_then(|i| args.get(i + 1).cloned())
}

/// Resolve CLI help before any command can attach, start a server or mutate state.
fn help_args(args: &[String]) -> Option<Vec<String>> {
    let sub = args.first()?.as_str();
    if sub.starts_with("__") {
        return None;
    }
    if matches!(sub, "orchestrator" | "workflow" | "decision") {
        return None; // Automation parsers own their option/value boundaries.
    }
    if matches!(
        sub,
        "status" | "doctor" | "image" | "completions" | "schema" | "agent-protocol"
    ) {
        return None; // these print their own help for --help/-h.
    }
    // API option scanners own their value boundaries and the help sentinel.
    if api::cli::API_COMMANDS.contains(&sub) && sub != "api" {
        return None;
    }
    if sub == "integration"
        && args.get(1).is_some_and(|arg| {
            matches!(
                arg.as_str(),
                "codex-progress" | "subagent" | "subagent-hook"
            )
        })
    {
        return None; // these adapters parse their own values and help flags.
    }
    let split = matches!(sub, "split-window" | "splitw");
    let binding = matches!(sub, "bind-key" | "bind");
    let confirm = matches!(sub, "confirm-before" | "confirm");
    let normalize = || {
        let group = if sub == "--machine" {
            Some("machine")
        } else if sub == "mcp" {
            Some("mcp")
        } else if sub == "api" || matches!(sub, "plugin" | "integration" | "machine" | "federation")
        {
            Some(sub)
        } else {
            None
        };
        // `mcp serve|config --help` keeps its subcommand so it prints that command's help.
        let sub_word = args
            .get(1)
            .map(String::as_str)
            .filter(|w| sub == "mcp" && matches!(*w, "serve" | "config"));
        group
            .into_iter()
            .chain(sub_word)
            .chain(std::iter::once("--help"))
            .map(str::to_owned)
            .collect()
    };
    let mut has_help = args.iter().skip(1).any(|arg| api::cli::is_help_flag(arg));
    let mut destructive = matches!(
        sub,
        "kill-server" | "kill-session" | "kill-pane" | "killp" | "kill-window" | "killw"
    ) || (sub == "plugin"
        && args
            .get(1)
            .is_some_and(|arg| matches!(arg.as_str(), "uninstall" | "unlink")))
        || (sub == "machine" && args.get(1).is_some_and(|arg| arg == "remove"));
    if confirm {
        let line = args
            .iter()
            .map(|arg| commands::quote(arg))
            .collect::<Vec<_>>()
            .join(" ");
        let mut command = commands::parse(&line);
        loop {
            match command {
                Ok(commands::Cmd::ConfirmBefore { command: inner, .. }) => {
                    has_help |= commands::tokenize(&inner)
                        .iter()
                        .any(|arg| api::cli::is_help_flag(arg));
                    command = commands::parse(&inner);
                }
                Ok(
                    commands::Cmd::KillServer
                    | commands::Cmd::KillSession { .. }
                    | commands::Cmd::KillPane
                    | commands::Cmd::KillWindow { .. },
                ) => {
                    destructive = true;
                    break;
                }
                _ => break,
            }
        }
    }
    if destructive && has_help {
        return Some(normalize());
    }
    let mut tail = args.iter().skip(1);
    while let Some(arg) = tail.next() {
        if arg == "--" {
            break;
        }
        if matches!(
            arg.as_str(),
            "--command"
                | "--message"
                | "--source"
                | "--pane"
                | "--seq"
                | "--label"
                | "--binary"
                | "--socket"
                | "--ssh-config"
                | "--workspace"
                | "--timeout-ms"
                | "--ref"
                | "--plugin"
                | "--limit"
                | "--prompt"
                | "--lang"
                | "--client"
                | "-t"
        ) || (matches!(sub, "new-window" | "neww") && arg == "-n")
            || (matches!(sub, "new" | "new-session") && arg == "-s")
            || (matches!(sub, "resize-pane" | "resizep") && matches!(arg.as_str(), "-x" | "-y"))
            || (confirm && arg == "-p")
        {
            tail.next(); // option values may be literal help flags.
            continue;
        }
        if arg == "--help" || (arg == "-h" && !split) {
            return Some(normalize());
        }
        if (binding || confirm) && !arg.starts_with('-') {
            break; // the binding key or wrapped command begins the payload.
        }
    }
    None
}

/// Top-level command names offered by "did you mean". Only consulted after the tmux-style
/// fallback parser has rejected the input, so it never shadows a valid command.
pub(crate) const SUGGESTABLE: &[&str] = &[
    "doctor",
    "status",
    "version",
    "help",
    "keys",
    "new",
    "new-session",
    "attach",
    "attach-session",
    "attach-workspace",
    "ls",
    "list-sessions",
    "kill-session",
    "kill-server",
    "integration",
    "agent-protocol",
    "mcp",
    "plugin",
    "profile",
    "account",
    "lan",
    "machine",
    "federation",
    "orchestrator",
    "workflow",
    "decision",
    "api",
    "server",
    "split-window",
    "new-window",
    "send-keys",
    "capture-pane",
    "kill-pane",
    "select-pane",
    "source-file",
    "bind-key",
    "set-option",
    "display-message",
    "completions",
    "schema",
];

fn suggest_command(input: &str) -> Option<&'static str> {
    cli_error::suggest(
        input,
        SUGGESTABLE
            .iter()
            .copied()
            .chain(api::cli::API_COMMANDS.iter().copied()),
    )
}

/// `--doctor` is an alias of `doctor`; `help <command>` is `<command> --help`.
fn rewrite_aliases(mut args: Vec<String>) -> Vec<String> {
    match args.first().map(String::as_str) {
        Some("--doctor") => args[0] = "doctor".into(),
        // `help pane list` is `pane list --help`.
        Some("help") if args.len() >= 2 && args.iter().skip(1).all(|a| !a.starts_with('-')) => {
            args.remove(0);
            args.push("--help".into());
        }
        // `ls --json` is `session list --json`, the structured listing.
        Some("ls" | "list-sessions") if args[1..] == ["--json"] => {
            args = ["session", "list", "--json"].map(String::from).to_vec();
        }
        _ => {}
    }
    args
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = crate::brand::paths() {
        eprintln!("{}", serde_json::json!({"error": error}));
        std::process::exit(2);
    }
    let args = rewrite_aliases(args);
    let args = help_args(&args).unwrap_or(args);
    let sub = args.first().map(|s| s.as_str()).unwrap_or("");
    let lang = client::lang();
    let res = match sub {
        #[cfg(windows)]
        "__pane_utf8" => {
            if crate::brand::env_os("PANE_ID").is_none() {
                Err(anyhow::anyhow!(
                    "internal pane bootstrap requires a CrewDesk pane"
                ))
            } else {
                match pane_utf8::run(std::env::args_os().skip(2)) {
                    Ok(code) => std::process::exit(code),
                    Err(e) => Err(e),
                }
            }
        }
        "__server" => server::run(),
        // Lets tests prove that each binary installs the crash hook; not in release builds.
        #[cfg(debug_assertions)]
        "__panic" => panic!("requested by __panic"),
        "__remote-api" => remote::transport_serve(),
        "machine" | "federation" | "--machine" => match remote::run(&args) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "server" if args.len() == 1 => server::run(),
        "doctor" => match doctor::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "image" => {
            const IMAGE_HELP: &str = "Usage: crewdesk-hub image show PATH [--pane pN] [--title TEXT]\n\nShow a PNG in this pane's floating image card (drag the header to move, the corner to\nresize, wheel to zoom, double-click to reset). Run it inside a CrewDesk pane; --pane\ndefaults to $CREWDESK_PANE_ID. Prints {\"result\":...} on success.\nExit codes: 0 shown, 1 daemon or image failure, 2 usage error.";
            let rest = &args[1..];
            let wants_help = |a: &[String]| {
                a.iter()
                    .any(|s| matches!(s.as_str(), "--help" | "-h" | "help"))
            };
            match rest.first().map(String::as_str) {
                Some("show") if wants_help(&rest[1..]) => {
                    println!("{IMAGE_HELP}");
                    std::process::exit(0)
                }
                Some("show") => match crate::image_preview::run_show_cli(&rest[1..]) {
                    Ok(code) => std::process::exit(code),
                    Err(e) => Err(e),
                },
                Some("--help" | "-h" | "help") => {
                    println!("{IMAGE_HELP}");
                    std::process::exit(0)
                }
                _ => {
                    eprintln!("{IMAGE_HELP}");
                    std::process::exit(2)
                }
            }
        }
        "completions" => match completions::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "schema" => match schema_cli::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "status" => match status_cli::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "lan" => match net::cli::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "profile" => match profile::cli::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "account" => match account::cli::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "orchestrator" => automation::orchestrator::run(&args[1..]),
        "decision" => automation::decision_cli::run(&args[1..]),
        "workflow" => automation::workflow::run(&args[1..]),
        "integration" => match integrations::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "agent-protocol" => match agent_protocol_cli::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "mcp" => match mcp::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "plugin" => match plugins::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "api" if args.get(1).is_some_and(|s| s == "serve") => {
            if args.len() != 2 {
                Err(cli_error::usage("usage: crewdesk-hub api serve"))
            } else {
                bridge::serve()
            }
        }
        "api" if args.get(1).is_some_and(|s| s == "schema") => {
            if args.len() != 2 {
                Err(cli_error::usage("usage: crewdesk-hub api schema"))
            } else {
                println!("{}", bridge::schema());
                Ok(())
            }
        }
        g if api::cli::API_COMMANDS.contains(&g) => {
            let current = crate::brand::env_var("PANE_ID")
                .ok()
                .and_then(|v| api::parse_pane_id(&v));
            let parsed = api::cli::parse(&args, current).map(|req| match std::env::current_dir() {
                Ok(here) => agent_session::cli::localize(req, &here),
                Err(_) => req,
            });
            match parsed {
                Ok(req) => {
                    let result = if g == "guard" && !guard::cli::wants_json(&args) {
                        guard::cli::run_human(req)
                    } else {
                        client::api(req)
                    };
                    match result {
                        Ok(code) => std::process::exit(code),
                        Err(e) => Err(e),
                    }
                }
                Err(help) if help == api::cli::HELP && g == "agent-session" => {
                    println!("{}", agent_session::HELP);
                    Ok(())
                }
                Err(help) if help == api::cli::HELP => {
                    println!("{}", tr(lang, "cli.api_help"));
                    println!(
                        "\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n\n{}",
                        workspace::HELP,
                        worktree::HELP,
                        bridge::HELP,
                        metadata::HELP,
                        inbox::cli::HELP,
                        collab::cli::HELP,
                        guard::HELP,
                        agent_session::HELP
                    );
                    Ok(())
                }
                Err(usage) => {
                    if matches!(g, "peer" | "msg" | "collab" | "task") {
                        eprintln!(
                            "{}",
                            serde_json::json!({"error":api::ApiError::invalid(usage)})
                        );
                        std::process::exit(2);
                    }
                    eprintln!("crewdesk-hub: {usage}");
                    // The JSON usage errors above stay one parseable line; text gets a hint.
                    eprintln!("Run `crewdesk-hub {g} --help` for usage.");
                    std::process::exit(2);
                }
            }
        }
        "" => client::attach(None, false).or_else(|error| {
            // A denied/failed connection must not turn into a fresh startup attempt.
            // Keep the existing create-session fallback for a live empty server.
            // A non-interactive caller is refused outright, not retried as a create.
            if error.downcast_ref::<cli_error::UsageError>().is_some()
                || error
                    .downcast_ref::<api::ApiError>()
                    .is_some_and(|failure| failure.code != "server_not_running")
            {
                Err(error)
            } else {
                client::attach(None, true)
            }
        }),
        "new" | "new-session" if args.iter().any(|a| a == "-d") => {
            client::new_detached(flag(&args, "-s"))
        }
        "new" | "new-session" => client::attach(flag(&args, "-s"), true),
        "attach" | "a" | "attach-session" => client::attach(flag(&args, "-t"), false),
        "attach-workspace" if args.len() == 2 => client::attach_workspace(&args[1]),
        "attach-workspace" => Err(cli_error::usage("usage: crewdesk-hub attach-workspace wN")),
        "__attach-workspace-epoch" if args.len() == 3 => {
            client::attach_workspace_epoch(&args[1], &args[2])
        }
        "__attach-workspace-epoch" => Err(cli_error::usage(
            "usage: crewdesk-hub __attach-workspace-epoch wN EXPECTED_EPOCH",
        )),
        "ls" | "list-sessions" => client::simple(Command::List),
        "kill-session" => match flag(&args, "-t") {
            Some(s) => client::simple(Command::Kill { session: s }),
            None => Err(cli_error::usage("usage: crewdesk-hub kill-session -t NAME")),
        },
        "kill-server" => client::simple(Command::KillServer),
        "keys" | "list-keys" => {
            println!("{}", tr(lang, "cli.keys"));
            Ok(())
        }
        "-V" | "--version" | "version" => {
            if args[1..] == ["--json"] {
                println!(
                    "{}",
                    serde_json::json!({"version": env!("CARGO_PKG_VERSION")})
                );
            } else {
                println!("crewdesk-hub {}", env!("CARGO_PKG_VERSION"));
            }
            Ok(())
        }
        "-h" | "--help" | "help" => {
            println!("{}", tr(lang, "cli.help"));
            println!(
                "\ncrewdesk-hub workspace|tab|worktree|events|integration|plugin --help\n{}",
                bridge::HELP
            );
            println!("\n{}", remote::HELP);
            println!("\n{}", automation::HELP);
            println!("\n{}", net::cli::HELP);
            println!("\n{}", status_cli::HELP);
            println!(
                "\nDiagnostics:\n  crewdesk-hub doctor [--json] [--verbose]  health checks, works without a daemon (alias: --doctor)\n  crewdesk-hub help <command>               same as <command> --help (also: help pane list)\n  crewdesk-hub completions <bash|zsh|fish|powershell>  print a shell completion script\n  crewdesk-hub schema [NAME] [--list]       JSON Schema of the --json output of status, doctor, events, version\n  NO_COLOR or a non-terminal stdout turns off glyphs and colors in tables\n\nExit codes: 0 ok, 1 runtime error, 2 usage error. Reference: docs/crewdesk-cli.md"
            );
            Ok(())
        }
        _ => {
            // any other tmux-style command is sent to the running server (e.g. source-file, set, bind-key)
            let line = args
                .iter()
                .map(|a| commands::quote(a))
                .collect::<Vec<_>>()
                .join(" ");
            match commands::parse(&line) {
                Ok(_) => client::simple(Command::Run { line }),
                Err(e) => {
                    let hint = suggest_command(sub)
                        .map(|name| format!("\nDid you mean `crewdesk-hub {name}`?"))
                        .unwrap_or_default();
                    Err(cli_error::usage(format!(
                        "{e}{hint}\n\n{}",
                        tr(lang, "cli.help")
                    )))
                }
            }
        }
    };
    if let Err(e) = res {
        eprintln!("crewdesk-hub: {e}");
        std::process::exit(cli_error::exit_code(&e));
    }
}

#[cfg(test)]
mod tests {
    use crate::i18n::{Lang, tr};

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// A help invocation stays help even through nested confirm-before
        /// and separators, while "--command" still owns its payload (53ddfc9, bdc6630).
        #[test]
        fn prop_cli_help_preserves_command_and_option_boundaries(
            name in "[a-z][a-z0-9]{1,18}",
            flag in prop::sample::select(vec!["--help", "-h"]),
            wrappers in 1usize..5,
        ) {
            let mut target = format!("kill-session -t {name} -- {flag}");
            for _ in 1..wrappers {
                target = format!("confirm-before {}", crate::commands::quote(&target));
            }
            let help = vec!["confirm-before".to_owned(), target];
            prop_assert_eq!(super::help_args(&help), Some(vec!["--help".into()]));

            let startup = ["new-window", "-n", name.as_str(), "--command", flag].map(str::to_owned);
            prop_assert_eq!(super::help_args(&startup), None);
        }
    }

    const HELP_KEYS: [&str; 3] = ["cli.help", "cli.keys", "cli.api_help"];

    #[test]
    fn destructive_help_cannot_be_hidden_by_options_or_a_separator() {
        for command in [
            "kill-server",
            "kill-session",
            "kill-pane",
            "killp",
            "kill-window",
            "killw",
        ] {
            for option in ["-n", "-s", "-x", "-y", "-t", "--message", "--"] {
                for help in ["--help", "-h"] {
                    let args = [command, option, help].map(str::to_owned);
                    assert_eq!(
                        super::help_args(&args),
                        Some(vec!["--help".into()]),
                        "{args:?}"
                    );
                }
            }
        }
        for args in [
            vec!["confirm-before", "kill-server", "--", "--help"],
            vec!["confirm-before", "kill-session -t main --help"],
            vec!["confirm", "confirm-before 'kill-window -t main:0 -h'"],
            vec!["confirm", "confirm-before", "kill-pane", "-n", "-h"],
        ] {
            let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
            assert_eq!(
                super::help_args(&args),
                Some(vec!["--help".into()]),
                "{args:?}"
            );
        }
        for args in [
            vec!["plugin", "uninstall", "agentcmd.wc", "--", "--help"],
            vec!["plugin", "unlink", "agentcmd.wc", "--message", "-h"],
            vec!["machine", "remove", "m1", "--label", "--help"],
        ] {
            let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
            assert_eq!(
                super::help_args(&args),
                Some(vec![args[0].clone(), "--help".into()]),
                "{args:?}"
            );
        }
        for command in ["new", "new-window", "split-window", "resize-pane"] {
            for option in ["-n", "-s", "-x", "-y"] {
                if matches!(
                    (command, option),
                    ("new", "-s") | ("new-window", "-n") | ("resize-pane", "-x" | "-y")
                ) {
                    continue;
                }
                let args = [command, option, "--help"].map(str::to_owned);
                assert_eq!(
                    super::help_args(&args),
                    Some(vec!["--help".into()]),
                    "{args:?}"
                );
            }
        }
    }

    #[test]
    fn help_respects_split_direction_and_command_payloads() {
        for args in [
            vec!["split-window", "-h"],
            vec!["splitw", "--command", "--help"],
            vec!["new-window", "--command", "-h"],
            vec!["pane", "send-text", "p1", "--", "--help"],
            vec![
                "integration",
                "report",
                "codex",
                "start",
                "--",
                "codex",
                "--help",
            ],
            vec!["bind-key", "v", "split-window", "-h"],
            vec!["confirm-before", "-p", "--help", "split-window", "-h"],
            vec!["__pane_utf8", "powershell.exe", "--help"],
        ] {
            let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
            assert_eq!(super::help_args(&args), None, "{args:?}");
        }
        let args = ["split-window", "-h", "--help"].map(str::to_owned);
        assert_eq!(super::help_args(&args), Some(vec!["--help".into()]));
        for flag in ["--help", "-h"] {
            for args in [
                vec![
                    "integration",
                    "report",
                    "codex",
                    "start",
                    "--source",
                    "s",
                    "--pane",
                    "p1",
                    "--message",
                    flag,
                ],
                vec!["machine", "rename", "m1", "--label", flag],
                vec!["new", "-d", "-s", flag],
                vec!["new-window", "-n", flag],
                vec!["debug-frame", "--message", flag],
            ] {
                let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
                assert_eq!(super::help_args(&args), None, "{args:?}");
            }
        }
    }

    #[test]
    fn aliases_rewrite_doctor_and_help_forms() {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(
            super::rewrite_aliases(s(&["--doctor", "--json"])),
            s(&["doctor", "--json"])
        );
        assert_eq!(
            super::rewrite_aliases(s(&["help", "pane"])),
            s(&["pane", "--help"])
        );
        assert_eq!(super::rewrite_aliases(s(&["help"])), s(&["help"]));
        assert_eq!(super::rewrite_aliases(s(&["ls"])), s(&["ls"]));
        // doctor and status own their help flag.
        assert_eq!(super::help_args(&s(&["doctor", "--help"])), None);
        assert_eq!(super::help_args(&s(&["doctor", "-h"])), None);
    }

    #[test]
    fn did_you_mean_covers_typos_but_not_valid_tmux_commands() {
        assert_eq!(super::suggest_command("docter"), Some("doctor"));
        assert_eq!(super::suggest_command("statu"), Some("status"));
        assert_eq!(super::suggest_command("workflw"), Some("workflow"));
        assert_eq!(super::suggest_command("frobnicate"), None);
        for valid in ["split-window", "send-keys", "source-file", "ls"] {
            assert_eq!(super::suggest_command(valid), None, "{valid}");
        }
    }

    /// Command, option and key names that the help texts must keep in zh-TW.
    const NAMES: [&str; 14] = [
        "kill-server",
        "kill-session",
        "send-keys",
        "capture-pane",
        "source-file",
        "bind-key",
        "send-text",
        "wait-output",
        "report-agent",
        "release-agent",
        "pane-titles",
        "confirm-close",
        "Ctrl-b",
        "--until",
    ];

    /// Flags such as `-d`, `-t`, `--direction`: tokens that start with `-` and a letter.
    fn flags(text: &str) -> Vec<&str> {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|w| {
                w.starts_with('-')
                    && w.trim_start_matches('-')
                        .starts_with(|c: char| c.is_ascii_alphabetic())
            })
            .collect()
    }

    /// Usage lines (`crewdesk-hub new [-d] [-s NAME]`, `pane split [TARGET] ...`): the command
    /// words (`crewdesk-hub new`, `pane split`) are never translated. The first line is a title;
    /// prose lines (ending in a period) are not usage lines.
    fn usage_heads(text: &str) -> Vec<String> {
        const GROUPS: [&str; 6] = [
            "crewdesk-hub ",
            "pane ",
            "agent ",
            "api ",
            "session ",
            "server ",
        ];
        text.lines()
            .skip(1)
            .map(str::trim)
            .filter(|l| !l.ends_with('.') && GROUPS.iter().any(|g| l.starts_with(g)))
            .map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
            .collect()
    }

    #[test]
    fn help_and_keys_are_non_empty_and_translated() {
        for key in HELP_KEYS {
            let (en, zh) = (tr(Lang::En, key), tr(Lang::ZhTw, key));
            assert!(!en.is_empty() && !zh.is_empty(), "{key}: empty text");
            assert_ne!(en, zh, "{key}: zh-TW equals English");
        }
    }

    #[test]
    fn english_help_keeps_its_original_first_lines() {
        assert!(
            tr(Lang::En, "cli.help")
                .starts_with("crewdesk-hub - a cross-platform terminal multiplexer")
        );
        assert!(tr(Lang::En, "cli.keys").starts_with("Prefix: Ctrl-b (configurable), then:"));
        assert!(
            tr(Lang::En, "cli.api_help")
                .starts_with("crewdesk-hub pane|agent|api|session|server  (herdr-style")
        );
    }

    #[test]
    fn zh_tw_help_uses_glossary_terms() {
        let main_help = tr(Lang::ZhTw, "cli.help");
        assert!(main_help.contains("工作階段") && main_help.contains("窗格"));
        let api_help = tr(Lang::ZhTw, "cli.api_help");
        assert!(api_help.contains("工作階段") && api_help.contains("窗格"));
        assert!(tr(Lang::ZhTw, "cli.keys").contains("窗格"));
    }

    #[test]
    fn command_names_and_flags_survive_translation() {
        for key in HELP_KEYS {
            let (en, zh) = (tr(Lang::En, key), tr(Lang::ZhTw, key));
            for head in usage_heads(en) {
                assert!(
                    zh.contains(head.as_str()),
                    "{key}: zh-TW lost usage '{head}'"
                );
            }
            for flag in flags(en) {
                assert!(zh.contains(flag), "{key}: zh-TW lost flag '{flag}'");
            }
        }
    }

    #[test]
    fn named_commands_and_keys_survive_translation() {
        let all_en: String = HELP_KEYS.iter().map(|k| tr(Lang::En, k)).collect();
        let all_zh: String = HELP_KEYS.iter().map(|k| tr(Lang::ZhTw, k)).collect();
        for name in NAMES {
            assert!(all_en.contains(name), "{name} is not in the English help");
            assert!(all_zh.contains(name), "zh-TW lost {name}");
        }
        assert!(
            tr(Lang::ZhTw, "cli.api_help").contains("pane split [TARGET] --direction right|down")
        );
    }
}
