//! `crewdesk-hub mcp config`: print-only setup snippets for using CrewDesk's MCP server from
//! Claude Code, Codex or any other stdio MCP client. It never writes a configuration file.
use serde_json::{Value, json};

const CLIENTS: [&str; 5] = ["claude", "claude-desktop", "codex", "generic", "all"];
const CLIENT_LIST: &str = "claude, claude-desktop, codex, generic or all";
/// Where Claude Desktop keeps its MCP servers on Windows (macOS: `~/Library/Application
/// Support/Claude/claude_desktop_config.json`).
const CLAUDE_DESKTOP_FILE: &str = r"%APPDATA%\Claude\claude_desktop_config.json";
/// Environment variables Codex must pass through to the server inside a CrewDesk pane.
const CODEX_ENV_VARS: [&str; 3] = ["CREWDESK_PANE_ID", "CREWDESK_SOCKET", "CREWDESK_HOME"];

pub(crate) const USAGE: &str =
    "usage: crewdesk-hub mcp config [--client claude|claude-desktop|codex|generic|all] [--json]";

struct Options {
    client: String,
    json: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        client: "all".into(),
        json: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => options.json = true,
            "--client" => {
                let value = iter.next().ok_or("--client needs a value")?;
                if !CLIENTS.contains(&value.as_str()) {
                    return Err(format!("unknown client {value}; use {CLIENT_LIST}"));
                }
                options.client = value.clone();
            }
            other => match other.strip_prefix("--client=") {
                Some(value) if CLIENTS.contains(&value) => options.client = value.into(),
                Some(value) => {
                    return Err(format!("unknown client {value}; use {CLIENT_LIST}"));
                }
                None => return Err(format!("unknown argument {other}")),
            },
        }
    }
    Ok(options)
}

fn shell_quote(path: &str) -> String {
    if path.chars().any(|c| c.is_whitespace() || c == '"') {
        format!("\"{}\"", path.replace('"', "\\\""))
    } else {
        path.to_string()
    }
}

pub(super) fn claude_command(exe: &str) -> String {
    // Forward slashes survive every shell on Windows.
    format!(
        "claude mcp add crewdesk -- {} mcp serve",
        shell_quote(&exe.replace('\\', "/"))
    )
}

fn codex_toml(exe: &str) -> String {
    let env: Vec<String> = CODEX_ENV_VARS
        .iter()
        .map(|v| crate::agent_inject::toml_str(v))
        .collect();
    format!(
        "[mcp_servers.crewdesk]\ncommand = {}\nargs = [\"mcp\", \"serve\"]\nenv_vars = [{}]\n",
        crate::agent_inject::toml_str(exe),
        env.join(", ")
    )
}

fn desktop_json(exe: &str) -> Value {
    json!({"mcpServers": {"crewdesk": {"command": exe, "args": ["mcp", "serve"]}}})
}

fn generic_json(exe: &str) -> Value {
    json!({"mcpServers": {"crewdesk": {"type": "stdio", "command": exe, "args": ["mcp", "serve"]}}})
}

/// The text (or JSON) to print. `exe` is the absolute path of crewdesk-hub.
pub(crate) fn render(args: &[String], exe: &str) -> Result<String, String> {
    let options = parse(args)?;
    let want = |name: &str| options.client == "all" || options.client == name;
    if options.json {
        let mut out = serde_json::Map::new();
        out.insert("command".into(), json!(exe));
        out.insert("args".into(), json!(["mcp", "serve"]));
        if want("claude") {
            out.insert("claude".into(), json!({"command": claude_command(exe)}));
        }
        if want("codex") {
            out.insert(
                "codex".into(),
                json!({"config_file": "~/.codex/config.toml", "toml": codex_toml(exe)}),
            );
        }
        if want("claude-desktop") {
            let mut desktop = desktop_json(exe);
            desktop["config_file"] = json!(CLAUDE_DESKTOP_FILE);
            out.insert("claude_desktop".into(), desktop);
        }
        if want("generic") {
            out.insert("generic".into(), generic_json(exe));
        }
        return Ok(serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default());
    }
    let mut text = String::new();
    if want("claude") {
        text.push_str(&format!(
            "# Claude Code (run once in a terminal)\n{}\n\n",
            claude_command(exe)
        ));
    }
    if want("claude-desktop") {
        text.push_str(&format!(
            "# Claude Desktop: merge into {CLAUDE_DESKTOP_FILE}, then restart the app\n{}\n\n",
            serde_json::to_string_pretty(&desktop_json(exe)).unwrap_or_default()
        ));
    }
    if want("codex") {
        text.push_str(&format!(
            "# Codex: append to ~/.codex/config.toml\n{}\n",
            codex_toml(exe)
        ));
    }
    if want("generic") {
        text.push_str(&format!(
            "# Any stdio MCP client (mcpServers JSON)\n{}\n\n",
            serde_json::to_string_pretty(&generic_json(exe)).unwrap_or_default()
        ));
    }
    text.push_str(
        "# Notes\n# This only prints; nothing was written. The pane tools need CREWDESK_PANE_ID, so start the agent inside a CrewDesk pane.\n",
    );
    Ok(text)
}

/// `--help` counts only when it is not the value of `--client`.
fn wants_help(args: &[String]) -> bool {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => return true,
            "--client" => {
                iter.next();
            }
            _ => {}
        }
    }
    false
}

/// A `--json` caller gets a parseable error on stderr instead of prose.
pub(crate) fn error_text(args: &[String], message: &str) -> String {
    if args.iter().any(|a| a == "--json") {
        json!({"error": {"code": "invalid_argument", "message": message}}).to_string()
    } else {
        format!("crewdesk-hub: mcp config: {message}\n{USAGE}")
    }
}

pub(crate) fn run(args: &[String]) -> anyhow::Result<i32> {
    if wants_help(args) {
        println!(
            "{USAGE}\nPrints setup for CrewDesk's MCP server. It never writes any configuration.\nClients: {CLIENT_LIST}. claude-desktop names the %APPDATA%\\Claude\\claude_desktop_config.json snippet."
        );
        return Ok(0);
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
        .unwrap_or_else(|_| "crewdesk-hub".into());
    match render(args, &exe) {
        Ok(text) => {
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
            Ok(0)
        }
        Err(e) => {
            eprintln!("{}", error_text(args, &e));
            Ok(2)
        }
    }
}
