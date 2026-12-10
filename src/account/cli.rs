//! Local account management. Output reports login-file presence only, never contents.
use super::Account;
use crate::cli_error::{usage, usage_bail, usage_ensure};
use anyhow::{Result, anyhow, bail};

pub const HELP: &str = "crewdesk-hub account add NAME [--description TEXT]\ncrewdesk-hub account list [--json]\ncrewdesk-hub account remove NAME [--purge]\n\nAn account keeps one person's tool sign-ins (Claude Code, Codex, gh, Gemini CLI) in its own\ndirectory, CREWDESK_HOME/accounts/NAME. Open a pane under it with --account NAME, then sign in\nthere. remove only unregisters and keeps the data; --purge also deletes it. See docs/accounts.md.";

const ADD_EXAMPLE: &str = "e.g. crewdesk-hub account add work --description \"Work subscription\"";

pub fn run(args: &[String]) -> Result<i32> {
    let Some(command) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return Ok(0);
    };
    if matches!(command, "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(0);
    }
    let home = super::home().map_err(|e| anyhow!(e.message))?;
    let path = super::managed_path_in(&home);
    match command {
        "list" => {
            usage_ensure!(
                args.len() == 1 || args.len() == 2 && args[1] == "--json",
                "account list accepts only --json; usage: crewdesk-hub account list [--json]"
            );
            let rows: Vec<_> = super::load_at(&path)
                .map_err(|e| anyhow!(e.message))?
                .iter()
                .map(|account| row(&home, account))
                .collect();
            if args.len() == 2 {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({ "accounts": rows }))?
                );
            } else if rows.is_empty() {
                println!("No accounts. Add one with: crewdesk-hub account add NAME");
            } else {
                for row in rows {
                    println!("{}", serde_json::to_string_pretty(&row)?);
                }
            }
        }
        "add" => {
            let name = args
                .get(1)
                .filter(|name| !name.starts_with("--"))
                .ok_or_else(|| usage(format!("account add requires NAME; {ADD_EXAMPLE}")))?
                .clone();
            let mut description = None;
            let mut index = 2;
            while index < args.len() {
                match args[index].as_str() {
                    "--description" => {
                        usage_ensure!(description.is_none(), "repeated --description");
                        let value = args.get(index + 1).ok_or_else(|| {
                            usage(format!("--description requires a value; {ADD_EXAMPLE}"))
                        })?;
                        description = Some(value.clone());
                        index += 2;
                    }
                    flag => usage_bail!(
                        "unknown account option: {flag}; use crewdesk-hub account --help"
                    ),
                }
            }
            let account = Account { name, description };
            account
                .validate()
                .map_err(|e| usage(format!("{}; {ADD_EXAMPLE}", e.message)))?;
            if super::load_at(&path)
                .map_err(|e| anyhow!(e.message))?
                .iter()
                .any(|a| a.name == account.name)
            {
                bail!("account {} already exists", account.name);
            }
            let root = super::create_data_dirs(&home, &account.name)
                .map(|root| shown(&root))
                .map_err(|e| anyhow!("cannot create the account directory: {e:#}"))?;
            super::edit_at(&path, |accounts| {
                if accounts.iter().any(|a| a.name == account.name) {
                    return Err(crate::api::ApiError::invalid("account already exists"));
                }
                accounts.push(account.clone());
                Ok(())
            })
            .map_err(|e| anyhow!(e.message))?;
            println!(
                "Added account {name}. Its sign-ins live in {root}.\nOpen a pane with --account {name} (or from the new-tab menu) and sign in there.",
                name = account.name,
                root = root.display()
            );
        }
        "remove" => {
            let purge = match args.len() {
                2 => false,
                3 if args[2] == "--purge" => true,
                _ => usage_bail!(
                    "usage: crewdesk-hub account remove NAME [--purge]; use crewdesk-hub account --help"
                ),
            };
            let name = &args[1];
            usage_ensure!(
                super::valid_name(name),
                "account name must match [a-z0-9][a-z0-9_-]{{0,31}}"
            );
            let saved = super::load_at(&path)
                .map_err(|e| anyhow!(e.message))?
                .into_iter()
                .enumerate()
                .find(|(_, a)| a.name == *name);
            let root = shown(&super::root_in(&home, name));
            if !(saved.is_some() || purge && root.exists()) {
                bail!("account not found: {name}");
            }
            // Unregister first: from here on no new pane can start under the account, so the
            // live-pane check below cannot be overtaken by a new pane before the delete.
            if saved.is_some() {
                super::edit_at(&path, |accounts| {
                    accounts.retain(|a| a.name != *name);
                    Ok(())
                })
                .map_err(|e| anyhow!(e.message))?;
            }
            if purge {
                let refusal = match live_panes_using(name) {
                    Ok(users) if users.is_empty() => None,
                    Ok(users) => Some(format!(
                        "account {name} is used by live pane(s) {}; close them first, or remove without --purge",
                        users.join(", ")
                    )),
                    Err(error) => Some(error.to_string()),
                };
                if let Some(refusal) = refusal {
                    if let Some((index, account)) = saved {
                        super::edit_at(&path, |accounts| {
                            if !accounts.iter().any(|a| a.name == account.name) {
                                accounts.insert(index.min(accounts.len()), account.clone());
                            }
                            Ok(())
                        })
                        .map_err(|e| {
                            anyhow!(
                                "{refusal}; re-registering the account also failed ({}), add it again with: crewdesk-hub account add {name}",
                                e.message
                            )
                        })?;
                    }
                    bail!("{refusal}");
                }
                let deleted = super::purge_data(&home, name).map_err(|e| {
                    anyhow!(
                        "account {name} was unregistered, but deleting {} failed and the directory may be partly deleted: {e:#}",
                        root.display()
                    )
                })?;
                if deleted {
                    println!("Removed account {name} and deleted {}.", root.display());
                } else {
                    println!("Removed account {name}; it had no data directory.");
                }
            } else {
                println!(
                    "Removed account {name}. Its data was kept in {}; delete it with: crewdesk-hub account remove {name} --purge",
                    root.display()
                );
            }
        }
        _ => usage_bail!("unknown account command: {command}; use crewdesk-hub account --help"),
    }
    Ok(0)
}

/// A path as the user would type it (no `\\?\` verbatim prefix).
fn shown(path: &std::path::Path) -> std::path::PathBuf {
    crate::process_path::for_child(path).unwrap_or_else(|_| path.to_owned())
}

fn row(home: &std::path::Path, account: &Account) -> serde_json::Value {
    let root = super::root_in(home, &account.name);
    let logins: serde_json::Map<_, _> = super::LOGIN_FILES
        .iter()
        .map(|(tool, file)| ((*tool).to_owned(), root.join(file).is_file().into()))
        .collect();
    serde_json::json!({
        "name": account.name,
        "description": account.description,
        "root": shown(&root),
        "logins": logins,
    })
}

/// Panes of the running hub that use `name`. No running hub means no live pane. Any other
/// failure refuses, because the purge cannot be proven safe.
fn live_panes_using(name: &str) -> Result<Vec<String>> {
    match crate::client::request(crate::api::Request::PaneList { session: None }) {
        Ok(crate::api::Reply::Json(list)) => Ok(super::panes_using(&list, name)),
        Ok(_) => bail!("cannot check live panes: unexpected hub reply; --purge refused"),
        Err(error) if error.code == "server_not_running" => Ok(Vec::new()),
        Err(error) => bail!(
            "cannot check live panes ({}); --purge refused",
            error.message
        ),
    }
}
