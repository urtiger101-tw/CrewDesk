/// Append a line to $CREWDESK_LOG (if set). Used to diagnose the detached server.
#[macro_export]
macro_rules! log {
    ($($t:tt)*) => {{
        if let Ok(paths) = $crate::brand::paths() {
            if let Some(p) = &paths.log {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "[{:?}] {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0), format!($($t)*));
            }
            }
        }
    }};
}

mod agent_detection;
mod api;
pub mod automation;
mod brand;
mod bridge;
mod client;
mod clipboard;
mod collab;
mod commands;
mod config;
mod copy;
#[cfg(feature = "desktop-core")]
mod desktop_backend;
#[cfg(feature = "bevy-desktop")]
mod desktop_bevy;
#[cfg(feature = "desktop-core")]
mod desktop_index_worker;
#[cfg(all(windows, feature = "desktop-core"))]
pub mod desktop_lifecycle;
#[cfg(feature = "desktop-core")]
pub mod desktop_model;
pub mod desktop_protocol;
#[cfg(test)]
mod desktop_reflow_tests;
pub mod desktop_sessions;
#[cfg(feature = "desktop")]
mod desktop_slint;
#[cfg(test)]
mod desktop_snapshot_budget;
#[cfg(feature = "desktop-core")]
mod desktop_view;
mod doctor;
mod events;
mod i18n;
mod inbox;
mod input;
mod integrations;
mod ipc;
mod keys;
mod layout;
mod metadata;
#[cfg(windows)]
mod pane_utf8;
mod persist;
mod plugins;
mod process_path;
mod process_tree;
mod proto;
mod remote;
mod render;
mod semantic;
mod server;
mod theme;
mod workspace;
mod worktree;

use i18n::tr;
use proto::Command;

/// Profile, daemon backend and session index shared by every desktop shell.
#[cfg(feature = "desktop-core")]
fn desktop_prepare() -> anyhow::Result<(
    desktop_backend::Backend,
    desktop_index_worker::IndexWorker,
    bool,
)> {
    let paths = brand::paths()?;
    std::fs::create_dir_all(&paths.home)?;
    config::ensure_desktop_profile(&paths.config)?;
    let mut backend = desktop_backend::Backend::new()?;
    let index = desktop_index_worker::IndexWorker::start(backend.sessions_handle());
    backend.set_session_refresh_callback(index.refresh_callback());
    let zh = i18n::Lang::detect() == Some(i18n::Lang::ZhTw);
    Ok((backend, index, zh))
}

/// Open the Slint desktop shell. On Windows `instance` is the single-instance guard;
/// a second launch raises this window through it.
#[cfg(feature = "desktop")]
pub fn desktop_run(
    #[cfg(windows)] mut instance: desktop_lifecycle::PrimaryInstance,
) -> anyhow::Result<()> {
    let (backend, index, zh) = desktop_prepare()?;
    let shell = desktop_slint::Shell::new(Box::new(backend), zh)
        .map_err(|error| anyhow::anyhow!("could not open the native desktop: {error}"))?;
    #[cfg(windows)]
    {
        let (position, size) = desktop_lifecycle::initial_window_bounds()?;
        shell
            .window()
            .set_position(slint::LogicalPosition::new(position[0], position[1]));
        shell
            .window()
            .set_size(slint::LogicalSize::new(size[0], size[1]));
        instance.start(shell.activator())?;
    }
    let result = shell
        .run()
        .map_err(|error| anyhow::anyhow!("could not open the native desktop: {error}"));
    drop(index);
    result
}

/// Open the Bevy desktop shell (`crewdesk-bevy`). Same daemon, protocol, profile and
/// single-instance guard as the Slint shell; only the renderer differs.
#[cfg(feature = "bevy-desktop")]
pub fn desktop_bevy_run(
    #[cfg(windows)] instance: desktop_lifecycle::PrimaryInstance,
) -> anyhow::Result<()> {
    let (backend, index, zh) = desktop_prepare()?;
    let options = desktop_bevy::Options {
        zh,
        #[cfg(windows)]
        bounds: Some(desktop_lifecycle::initial_window_bounds()?),
        #[cfg(not(windows))]
        bounds: None,
    };
    #[cfg(windows)]
    let result = desktop_bevy::run(Box::new(backend), options, instance);
    #[cfg(not(windows))]
    let result = desktop_bevy::run(Box::new(backend), options);
    drop(index);
    result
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
    // API option scanners own their value boundaries and the help sentinel.
    if api::cli::API_COMMANDS.contains(&sub) && sub != "api" {
        return None;
    }
    if sub == "integration" && args.get(1).is_some_and(|arg| arg == "codex-progress") {
        return None; // this adapter parses its own file/title values and help flags.
    }
    let split = matches!(sub, "split-window" | "splitw");
    let binding = matches!(sub, "bind-key" | "bind");
    let confirm = matches!(sub, "confirm-before" | "confirm");
    let normalize = || {
        let group = if sub == "--machine" {
            Some("machine")
        } else if sub == "api" || matches!(sub, "plugin" | "integration" | "machine" | "federation")
        {
            Some(sub)
        } else {
            None
        };
        group
            .into_iter()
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

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = crate::brand::paths() {
        eprintln!("{}", serde_json::json!({"error": error}));
        std::process::exit(2);
    }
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
        "__remote-api" => remote::transport_serve(),
        "machine" | "federation" | "--machine" => match remote::run(&args) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "server" if args.len() == 1 => server::run(),
        "doctor" => doctor::run(&args[1..]),
        "orchestrator" => automation::orchestrator::run(&args[1..]),
        "decision" => automation::decision_cli::run(&args[1..]),
        "workflow" => automation::workflow::run(&args[1..]),
        "integration" => match integrations::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "plugin" => match plugins::run(&args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        "api" if args.get(1).is_some_and(|s| s == "serve") => {
            if args.len() != 2 {
                Err(anyhow::anyhow!("usage: crewdesk-cli api serve"))
            } else {
                bridge::serve()
            }
        }
        "api" if args.get(1).is_some_and(|s| s == "schema") => {
            if args.len() != 2 {
                Err(anyhow::anyhow!("usage: crewdesk-cli api schema"))
            } else {
                println!("{}", bridge::schema());
                Ok(())
            }
        }
        g if api::cli::API_COMMANDS.contains(&g) => {
            let current = crate::brand::env_var("PANE_ID")
                .ok()
                .and_then(|v| api::parse_pane_id(&v));
            match api::cli::parse(&args, current) {
                Ok(req) => match client::api(req) {
                    Ok(code) => std::process::exit(code),
                    Err(e) => Err(e),
                },
                Err(help) if help == api::cli::HELP => {
                    println!("{}", tr(lang, "cli.api_help"));
                    println!(
                        "\n{}\n{}\n{}\n{}\n{}\n{}",
                        workspace::HELP,
                        worktree::HELP,
                        bridge::HELP,
                        metadata::HELP,
                        inbox::cli::HELP,
                        collab::cli::HELP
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
                    eprintln!("crew: {usage}");
                    std::process::exit(2);
                }
            }
        }
        "" => client::attach(None, false).or_else(|error| {
            // A denied/failed connection must not turn into a fresh startup attempt.
            // Keep the existing create-session fallback for a live empty server.
            if error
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
        "attach-workspace" => Err(anyhow::anyhow!("usage: crewdesk-cli attach-workspace wN")),
        "__attach-workspace-epoch" if args.len() == 3 => {
            client::attach_workspace_epoch(&args[1], &args[2])
        }
        "__attach-workspace-epoch" => Err(anyhow::anyhow!(
            "usage: crewdesk-cli __attach-workspace-epoch wN EXPECTED_EPOCH"
        )),
        "ls" | "list-sessions" => client::simple(Command::List),
        "kill-session" => match flag(&args, "-t") {
            Some(s) => client::simple(Command::Kill { session: s }),
            None => Err(anyhow::anyhow!("usage: crewdesk-cli kill-session -t NAME")),
        },
        "kill-server" => client::simple(Command::KillServer),
        "keys" | "list-keys" => {
            println!("{}", tr(lang, "cli.keys"));
            Ok(())
        }
        "-V" | "--version" | "version" => {
            println!("crewdesk-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "-h" | "--help" | "help" => {
            println!("{}", tr(lang, "cli.help"));
            println!(
                "\ncrewdesk-cli workspace|tab|worktree|events|integration|plugin --help\n{}",
                bridge::HELP
            );
            println!("\n{}", remote::HELP);
            println!("\n{}", automation::HELP);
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
                Err(e) => Err(anyhow::anyhow!("{e}\n\n{}", tr(lang, "cli.help"))),
            }
        }
    };
    if let Err(e) = res {
        eprintln!("crew: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use crate::i18n::{Lang, tr};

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

    /// Usage lines (`crewdesk-cli new [-d] [-s NAME]`, `pane split [TARGET] ...`): the command
    /// words (`crewdesk-cli new`, `pane split`) are never translated. The first line is a title;
    /// prose lines (ending in a period) are not usage lines.
    fn usage_heads(text: &str) -> Vec<String> {
        const GROUPS: [&str; 6] = [
            "crewdesk-cli ",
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
                .starts_with("crewdesk-cli - a cross-platform terminal multiplexer")
        );
        assert!(tr(Lang::En, "cli.keys").starts_with("Prefix: Ctrl-b (configurable), then:"));
        assert!(
            tr(Lang::En, "cli.api_help")
                .starts_with("crewdesk-cli pane|agent|api|session|server  (herdr-style")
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
