//! `crewdesk-hub completions <bash|zsh|fish|powershell>`: static shell completion scripts.
//! The script is generated from the CLI's own command word lists, so it cannot drift from them.
use crate::cli_error::{usage, usage_bail};
use anyhow::Result;

const USAGE: &str = "usage: crewdesk-hub completions <bash|zsh|fish|powershell>";
const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

const HELP: &str = "usage: crewdesk-hub completions <bash|zsh|fish|powershell>
Print a shell completion script for crewdesk-hub on stdout. Nothing is installed or written.
  bash        source <(crewdesk-hub completions bash)
  zsh         crewdesk-hub completions zsh > \"${fpath[1]}/_crewdesk-hub\"
  fish        crewdesk-hub completions fish > ~/.config/fish/completions/crewdesk-hub.fish
  powershell  crewdesk-hub completions powershell | Out-String | Invoke-Expression
Completes command names and the subcommands of each command group.";

/// Subcommands of the groups that have them (the `pane` and `agent` lists come from the parser).
fn groups() -> Vec<(&'static str, Vec<&'static str>)> {
    let fixed: &[(&str, &[&str])] = &[
        ("session", &["list"]),
        ("server", &["stop"]),
        ("api", &["snapshot", "serve", "schema"]),
        (
            "workspace",
            &["list", "get", "create", "rename", "move", "focus", "close"],
        ),
        (
            "tab",
            &["list", "get", "create", "rename", "move", "focus", "close"],
        ),
        ("worktree", &["list", "create", "open", "remove"]),
        ("events", &["list", "wait"]),
        ("peer", &["list"]),
        ("msg", &["send", "list", "read", "ack"]),
        ("collab", &["schema", "agents", "register", "heartbeat"]),
        (
            "task",
            &[
                "create", "list", "get", "claim", "accept", "progress", "complete", "fail",
                "approve", "revise", "pause", "resume", "takeover", "cancel", "done", "reassign",
            ],
        ),
        ("profile", &["list", "add", "remove"]),
        ("account", &["list", "add", "remove"]),
        ("mcp", &["serve", "config"]),
        (
            "plugin",
            &[
                "marketplace",
                "inspect",
                "install",
                "agentcmd",
                "link",
                "update",
                "list",
                "enable",
                "disable",
                "unlink",
                "uninstall",
                "config-dir",
                "state-dir",
                "action",
                "log",
            ],
        ),
        (
            "machine",
            &[
                "add",
                "list",
                "rename",
                "enable",
                "disable",
                "remove",
                "status",
                "reconnect",
                "attach",
            ],
        ),
        ("federation", &["list", "workspaces", "agents", "watch"]),
        (
            "lan",
            &["enable", "disable", "status", "pair", "devices", "revoke"],
        ),
        ("completions", &SHELLS),
    ];
    let mut out: Vec<(&'static str, Vec<&'static str>)> = vec![
        ("pane", crate::api::cli::PANE_WORDS.to_vec()),
        ("agent", crate::api::cli::AGENT_WORDS.to_vec()),
        (
            "agent-session",
            crate::agent_session::cli::SUBCOMMANDS.to_vec(),
        ),
    ];
    out.extend(fixed.iter().map(|(g, s)| (*g, s.to_vec())));
    out
}

/// Every top-level word worth completing, sorted and without duplicates.
fn top_level() -> Vec<&'static str> {
    let mut words: Vec<&'static str> = crate::SUGGESTABLE
        .iter()
        .chain(crate::api::cli::API_COMMANDS)
        .copied()
        .collect();
    words.extend(groups().iter().map(|(g, _)| *g));
    words.sort_unstable();
    words.dedup();
    words
}

pub(crate) fn script(shell: &str) -> Option<String> {
    let top = top_level();
    let groups = groups();
    let words = top.join(" ");
    Some(match shell {
        "bash" => {
            let mut cases = String::new();
            for (group, subs) in &groups {
                cases.push_str(&format!("    {group}) words=\"{}\" ;;\n", subs.join(" ")));
            }
            format!(
                "# bash completion for crewdesk-hub\n_crewdesk_hub() {{\n  local cur words\n  cur=\"${{COMP_WORDS[COMP_CWORD]}}\"\n  if [ \"$COMP_CWORD\" -eq 1 ]; then\n    words=\"{words} --help --version\"\n  elif [ \"$COMP_CWORD\" -gt 2 ]; then\n    words=\"--help\"\n  else\n    case \"${{COMP_WORDS[1]}}\" in\n{cases}    *) words=\"--help\" ;;\n    esac\n  fi\n  COMPREPLY=( $(compgen -W \"$words\" -- \"$cur\") )\n}}\ncomplete -F _crewdesk_hub crewdesk-hub\n"
            )
        }
        "zsh" => {
            let mut cases = String::new();
            for (group, subs) in &groups {
                cases.push_str(&format!("    {group}) compadd -- {} ;;\n", subs.join(" ")));
            }
            format!(
                "#compdef crewdesk-hub\n# zsh completion for crewdesk-hub\n_crewdesk_hub() {{\n  if (( CURRENT == 2 )); then\n    compadd -- {words} --help --version\n  elif (( CURRENT > 3 )); then\n    compadd -- --help\n  else\n    case $words[2] in\n{cases}    *) compadd -- --help ;;\n    esac\n  fi\n}}\nif [ \"$funcstack[1]\" = \"_crewdesk-hub\" ]; then\n  _crewdesk_hub \"$@\"\nelse\n  compdef _crewdesk_hub crewdesk-hub\nfi\n"
            )
        }
        "fish" => {
            let mut out = format!(
                "# fish completion for crewdesk-hub\ncomplete -c crewdesk-hub -f\ncomplete -c crewdesk-hub -n '__fish_use_subcommand' -a '{words}'\n"
            );
            for (group, subs) in &groups {
                out.push_str(&format!(
                    "complete -c crewdesk-hub -n '__fish_seen_subcommand_from {group}; and not __fish_seen_subcommand_from {0}' -a '{0}'\n",
                    subs.join(" ")
                ));
            }
            out
        }
        "powershell" => {
            let mut table = String::new();
            for (group, subs) in &groups {
                let quoted: Vec<String> = subs.iter().map(|s| format!("'{s}'")).collect();
                table.push_str(&format!("    '{group}' = @({})\n", quoted.join(", ")));
            }
            let top: Vec<String> = top.iter().map(|s| format!("'{s}'")).collect();
            format!(
                "# PowerShell completion for crewdesk-hub\nRegister-ArgumentCompleter -Native -CommandName crewdesk-hub -ScriptBlock {{\n  param($wordToComplete, $commandAst, $cursorPosition)\n  $groups = @{{\n{table}  }}\n  $tokens = @($commandAst.CommandElements | ForEach-Object {{ $_.ToString() }})\n  $position = if ($wordToComplete) {{ $tokens.Count - 1 }} else {{ $tokens.Count }}\n  if ($position -le 1) {{\n    $candidates = @({}, '--help', '--version')\n  }} elseif ($position -eq 2 -and $groups.ContainsKey($tokens[1])) {{\n    $candidates = $groups[$tokens[1]]\n  }} else {{\n    $candidates = @('--help')\n  }}\n  $candidates | Where-Object {{ $_ -like \"$wordToComplete*\" }} | ForEach-Object {{\n    [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)\n  }}\n}}\n",
                top.join(", ")
            )
        }
        _ => return None,
    })
}

/// Exit code: 0 printed (or help), usage errors via `Err` (exit 2).
pub(crate) fn run(args: &[String]) -> Result<i32> {
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        println!("{HELP}");
        return Ok(0);
    }
    match args {
        [word] if word == "help" => {
            println!("{HELP}");
            Ok(0)
        }
        [shell] => match script(shell) {
            Some(text) => {
                print!("{text}");
                Ok(0)
            }
            None => {
                let hint = crate::cli_error::suggest(shell, SHELLS)
                    .map(|s| format!("\nDid you mean `crewdesk-hub completions {s}`?"))
                    .unwrap_or_default();
                usage_bail!(
                    "unknown shell '{shell}'; expected one of: {}{hint}\n{USAGE}",
                    SHELLS.join(", ")
                )
            }
        },
        _ => Err(usage(USAGE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shell_lists_commands_and_group_subcommands() {
        for shell in SHELLS {
            let text = script(shell).unwrap();
            for word in [
                "doctor",
                "status",
                "pane",
                "mcp",
                "completions",
                "schema",
                "events",
            ] {
                assert!(text.contains(word), "{shell} misses {word}");
            }
            assert!(
                text.contains("wait-output"),
                "{shell} misses pane subcommands"
            );
            assert!(text.contains("crewdesk-hub"), "{shell}");
            assert!(text.is_ascii(), "{shell}");
        }
        assert!(script("tcsh").is_none());
        let zsh = script("zsh").unwrap();
        assert!(zsh.starts_with("#compdef crewdesk-hub\n"));
        assert!(zsh.contains("if [ \"$funcstack[1]\" = \"_crewdesk-hub\" ]; then\n  _crewdesk_hub \"$@\"\nelse\n  compdef _crewdesk_hub crewdesk-hub\nfi"));
        assert!(script("bash").unwrap().contains("-gt 2"));
        assert!(
            script("fish")
                .unwrap()
                .contains("; and not __fish_seen_subcommand_from")
        );
        assert!(script("powershell").unwrap().contains("$position -eq 2"));
    }

    #[test]
    fn top_level_is_unique_and_covers_the_command_lists() {
        let top = top_level();
        let mut sorted = top.clone();
        sorted.dedup();
        assert_eq!(top, sorted);
        for word in crate::SUGGESTABLE
            .iter()
            .chain(crate::api::cli::API_COMMANDS)
        {
            assert!(top.contains(word), "{word}");
        }
    }

    #[test]
    fn usage_errors_are_usage_errors() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for args in [a(&[]), a(&["nushell"]), a(&["bash", "zsh"])] {
            let error = run(&args).unwrap_err();
            assert_eq!(crate::cli_error::exit_code(&error), 2, "{args:?}");
        }
        let hint = run(&a(&["pwsh"])).unwrap_err().to_string();
        assert!(hint.contains("powershell"), "{hint}");
        assert_eq!(run(&a(&["--help"])).unwrap(), 0);
        assert_eq!(run(&a(&["bash", "--help"])).unwrap(), 0);
        assert_eq!(run(&a(&["nope", "-h"])).unwrap(), 0);
        assert_eq!(run(&a(&["bash"])).unwrap(), 0);
    }
}
