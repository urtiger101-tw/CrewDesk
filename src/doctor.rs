//! Read-only diagnostics from the daemon actually serving this socket.
use crate::api::{Reply, Request};
use serde_json::{Value, json};

pub const HELP: &str = "crewdesk-hub doctor [--json]  Show client/daemon paths, socket, version and environment hazards";

pub fn snapshot() -> Value {
    let hazards: Vec<_> = ["NO_COLOR", "TERM", "CLICOLOR", "FORCE_COLOR"]
        .into_iter()
        .filter_map(|name| {
            let value = std::env::var(name).ok()?;
            let hazardous = match name {
                "NO_COLOR" => !value.is_empty(),
                "TERM" => value == "dumb",
                _ => value == "0",
            };
            hazardous.then(
                || json!({"name": name, "value": if name == "NO_COLOR" { "set" } else { &value }}),
            )
        })
        .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "executable": std::env::current_exe().ok(),
        "socket": crate::ipc::base_name(),
        "started_at_unix_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(),
        "environment_hazards": hazards,
        "pane_color_policy": "inherited NO_COLOR removed; TERM=xterm-256color; COLORTERM=truecolor; explicit pane overrides win",
        "chrome_color_policy": "resolved from each attaching client's environment and configured theme"
    })
}

pub fn run(args: &[String]) -> anyhow::Result<()> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        println!("{HELP}");
        return Ok(());
    }
    if !args.is_empty() && args != ["--json"] {
        return Err(crate::cli_error::usage(format!("usage: {HELP}")));
    }
    let Reply::Json(mut value) = crate::client::request(Request::ServerDoctor)? else {
        anyhow::bail!("unexpected doctor response; update the daemon");
    };
    value["client_executable"] = serde_json::to_value(std::env::current_exe().ok())?;
    value["client_version"] = env!("CARGO_PKG_VERSION").into();
    value["client_socket"] = crate::ipc::base_name().into();
    if args.is_empty() {
        println!(
            "Client {} / daemon {} (PID {})",
            env!("CARGO_PKG_VERSION"),
            value["version"].as_str().unwrap_or("unavailable"),
            value["pid"]
        );
        println!(
            "Client executable: {}",
            value["client_executable"].as_str().unwrap_or("unavailable")
        );
        println!(
            "Socket: {}",
            value["client_socket"].as_str().unwrap_or("unavailable")
        );
        println!(
            "Daemon executable: {}",
            value["executable"].as_str().unwrap_or("unavailable")
        );
        println!(
            "Daemon start (Unix milliseconds): {}",
            value["started_at_unix_ms"]
        );
        println!(
            "Daemon environment hazards: {}",
            value["environment_hazards"]
        );
        println!(
            "Pane colors: {}",
            value["pane_color_policy"].as_str().unwrap_or("unavailable")
        );
        println!(
            "Chrome colors: {}",
            value["chrome_color_policy"]
                .as_str()
                .unwrap_or("unavailable")
        );
    } else {
        println!("{}", json!({"result": value}));
    }
    Ok(())
}
