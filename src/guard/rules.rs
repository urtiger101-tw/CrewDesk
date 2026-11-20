//! Sensitive-command tokeniser and rule matcher for API shell input.
//!
//! Splits shell lines on unquoted `;`, `&&`, `||`, `|`, `&`, and newlines while respecting
//! single and double quotes, then inspects each command's normalised head and arguments.

/// Match `input` against the built-in sensitive-command rules, returning the first matched rule id.
pub(crate) fn check(input: &str) -> Option<&'static str> {
    for cmd in split_commands(input) {
        if let Some(rule) = check_command(&cmd) {
            return Some(rule);
        }
    }
    None
}

/// Split `input` into individual shell commands and their unquoted/unwrapped tokens.
fn split_commands(input: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut current_cmd: Vec<String> = Vec::new();
    let mut current_tok = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;

    let finish_tok = |cmd: &mut Vec<String>, tok: &mut String, active: &mut bool| {
        if *active {
            cmd.push(std::mem::take(tok));
            *active = false;
        }
    };
    let finish_cmd = |cmds: &mut Vec<Vec<String>>, cmd: &mut Vec<String>| {
        if !cmd.is_empty() {
            cmds.push(std::mem::take(cmd));
        }
    };

    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    current_tok.push(c);
                }
            }
            Some('"') => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' && chars.peek() == Some(&'"') {
                    current_tok.push('"');
                    chars.next();
                } else {
                    current_tok.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_token = true;
                }
                ' ' | '\t' => {
                    finish_tok(&mut current_cmd, &mut current_tok, &mut in_token);
                }
                ';' | '\n' | '\r' => {
                    finish_tok(&mut current_cmd, &mut current_tok, &mut in_token);
                    finish_cmd(&mut commands, &mut current_cmd);
                }
                '&' => {
                    if chars.peek() == Some(&'&') {
                        chars.next();
                    }
                    finish_tok(&mut current_cmd, &mut current_tok, &mut in_token);
                    finish_cmd(&mut commands, &mut current_cmd);
                }
                '|' => {
                    if chars.peek() == Some(&'|') {
                        chars.next();
                    }
                    finish_tok(&mut current_cmd, &mut current_tok, &mut in_token);
                    finish_cmd(&mut commands, &mut current_cmd);
                }
                _ => {
                    current_tok.push(c);
                    in_token = true;
                }
            },
            Some(_) => unreachable!(),
        }
    }
    finish_tok(&mut current_cmd, &mut current_tok, &mut in_token);
    finish_cmd(&mut commands, &mut current_cmd);
    commands
}

/// True when `tok` looks like an environment assignment `NAME=VALUE`.
fn is_env_assignment(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Normalise a command executable token to its lowercased stem (e.g. `/usr/bin/git` or
/// `C:\Program Files\Git\cmd\git.exe` -> `"git"`).
fn command_stem(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat"] {
        if let Some(stripped) = lower.strip_suffix(ext) {
            return stripped.to_string();
        }
    }
    lower
}

/// Skip leading env assignments and thin command wrappers (`sudo`, `env`, `command`, `nohup`).
fn unwrap_command(tokens: &[String]) -> Option<(String, &[String])> {
    let mut i = 0;
    while i < tokens.len() {
        if is_env_assignment(&tokens[i]) {
            i += 1;
            continue;
        }
        let stem = command_stem(&tokens[i]);
        match stem.as_str() {
            "env" | "command" | "nohup" | "exec" => {
                i += 1;
                while i < tokens.len() && tokens[i].starts_with('-') && tokens[i] != "--" {
                    i += 1;
                }
                if i < tokens.len() && tokens[i] == "--" {
                    i += 1;
                }
                continue;
            }
            "sudo" => {
                i += 1;
                while i < tokens.len() && tokens[i].starts_with('-') {
                    let flag = tokens[i].as_str();
                    i += 1;
                    if matches!(flag, "-u" | "-g" | "-C" | "-p" | "-r" | "-t" | "-T")
                        && i < tokens.len()
                    {
                        i += 1;
                    }
                    if flag == "--" {
                        break;
                    }
                }
                continue;
            }
            _ => return Some((stem, &tokens[i + 1..])),
        }
    }
    None
}

fn check_command(tokens: &[String]) -> Option<&'static str> {
    let (cmd, args) = unwrap_command(tokens)?;
    match cmd.as_str() {
        "git" => check_git(args),
        "rm" => check_powershell_remove_item(args).or_else(|| check_rm(args)),
        "remove-item" | "ri" | "del" | "erase" => check_powershell_remove_item(args),
        "rd" | "rmdir" => check_powershell_remove_item(args).or_else(|| check_rd(args)),
        _ => None,
    }
}

/// Find the git subcommand and its arguments, skipping global git options (`-C dir`, `-c k=v`, ...).
fn git_subcommand(args: &[String]) -> Option<(&str, &[String])> {
    let mut i = 0;
    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--" {
            return None;
        }
        if matches!(
            tok,
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--config-env"
                | "--super-prefix"
                | "--exec-path"
        ) {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return Some((tok, &args[i + 1..]));
    }
    None
}

fn check_git(args: &[String]) -> Option<&'static str> {
    let (sub, rest) = git_subcommand(args)?;
    match sub {
        "push" => check_git_push(rest),
        "reset" => check_git_reset(rest),
        "clean" => check_git_clean(rest),
        _ => None,
    }
}

fn check_git_push(args: &[String]) -> Option<&'static str> {
    let mut after_double_dash = false;
    let mut i = 0;
    while i < args.len() {
        let tok = args[i].as_str();
        i += 1;
        if !after_double_dash {
            if tok == "--" {
                after_double_dash = true;
                continue;
            }
            if tok == "--force" {
                return Some("git-push-force");
            }
            if tok == "--force-with-lease"
                || tok.starts_with("--force-with-lease=")
                || tok == "--force-if-includes"
            {
                continue;
            }
            if matches!(
                tok,
                "-o" | "--push-option" | "--repo" | "--receive-pack" | "--exec"
            ) {
                i += 1;
                continue;
            }
            if tok.starts_with("--") {
                continue;
            }
            if tok.starts_with('-') && tok.len() >= 2 {
                if tok[1..].contains('f') {
                    return Some("git-push-force");
                }
                continue;
            }
        }
        // Positional refspec starting with '+' (e.g. `+main`, `+HEAD:main`).
        if tok.starts_with('+') && tok.len() > 1 {
            return Some("git-push-force");
        }
    }
    None
}

fn check_git_reset(args: &[String]) -> Option<&'static str> {
    for tok in args {
        if tok == "--" {
            break;
        }
        if tok == "--hard" {
            return Some("git-reset-hard");
        }
    }
    None
}

fn check_git_clean(args: &[String]) -> Option<&'static str> {
    let mut i = 0;
    let mut has_force = false;
    let mut dry_run = false;
    while i < args.len() {
        let tok = args[i].as_str();
        i += 1;
        if tok == "--" {
            break;
        }
        if matches!(tok, "-e" | "--exclude") {
            i += 1;
            continue;
        }
        if tok == "--force" {
            has_force = true;
        } else if tok == "--dry-run" {
            dry_run = true;
        } else if tok.starts_with('-') && !tok.starts_with("--") && tok.len() >= 2 {
            let flags = &tok[1..];
            if flags.contains('f') {
                has_force = true;
            }
            if flags.contains('n') {
                dry_run = true;
            }
        }
    }
    (has_force && !dry_run).then_some("git-clean-force")
}

fn check_rm(args: &[String]) -> Option<&'static str> {
    let mut has_recursive = false;
    let mut has_force = false;
    for tok in args {
        if tok == "--" {
            break;
        }
        if tok == "--recursive" {
            has_recursive = true;
        } else if tok == "--force" {
            has_force = true;
        } else if tok.starts_with('-')
            && !tok.starts_with("--")
            && tok.len() >= 2
            && tok[1..].chars().all(|c| {
                matches!(
                    c,
                    'r' | 'R' | 'f' | 'i' | 'I' | 'd' | 'v' | 'P' | 'W' | 'x' | 'q'
                )
            })
        {
            if tok[1..].contains(['r', 'R']) {
                has_recursive = true;
            }
            if tok[1..].contains('f') {
                has_force = true;
            }
        }
    }
    (has_recursive && has_force).then_some("rm-rf")
}

fn is_ps_switch(arg: &str, name: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix('-') else {
        return false;
    };
    if rest == name {
        return true;
    }
    if let Some(val) = rest.strip_prefix(&format!("{name}:")) {
        return matches!(val, "$true" | "true" | "1");
    }
    false
}

fn check_powershell_remove_item(args: &[String]) -> Option<&'static str> {
    let mut has_recurse = false;
    let mut has_force = false;
    for tok in args {
        if tok == "--" {
            break;
        }
        if is_ps_switch(tok, "recurse") {
            has_recurse = true;
        } else if is_ps_switch(tok, "force") {
            has_force = true;
        }
    }
    (has_recurse && has_force).then_some("remove-item-recurse-force")
}

fn check_rd(args: &[String]) -> Option<&'static str> {
    for tok in args {
        if tok == "--" {
            break;
        }
        let lower = tok.to_ascii_lowercase();
        if matches!(lower.as_str(), "/s" | "/s/q" | "/q/s") {
            return Some("rd-s");
        }
    }
    None
}
