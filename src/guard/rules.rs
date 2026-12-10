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

/// Short option letters that consume the rest of their token as a value in `git push`.
/// `git push -ofoo` sets `--push-option=foo`; an `f` inside that value is not a force flag.
const PUSH_VALUE_SHORT: [char; 1] = ['o'];

/// Short option letters that consume a value in `git clean`. `-e<pattern>` and `-e <pattern>`
/// exclude a pattern, so `-enode_modules` must not be read as `-e -n -o ...`: the `n` there is
/// part of the pattern and is not a dry run.
const CLEAN_VALUE_SHORT: [char; 1] = ['e'];

/// Long options that take a value, so the next token is not read as a flag.
const VALUE_LONG: [&str; 5] = ["exclude", "push-option", "repo", "receive-pack", "exec"];

/// Result of walking one git subcommand's arguments.
struct ShortOptions<'a> {
    /// Flag letters from short-option groups, with value-taking options already consumed.
    flags: Vec<char>,
    long_force: bool,
    long_dry_run: bool,
    /// Positional arguments, including anything after `--`.
    positionals: Vec<&'a str>,
}

/// Walk `args` once, resolving short-option groups by `value_letters`. Handles:
/// - a group of flags (`-fd`, `-xfd`, `-nf`) -> each letter is a flag;
/// - an attached value (`-enode_modules`, `-ofoo`) -> the rest of the token is a value, so no
///   letter inside it is read as a flag;
/// - a separated value (`-e node_modules`) -> the next token is consumed;
/// - `--` -> every later token is positional and never an option.
fn walk_short_options<'a>(args: &'a [String], value_letters: &[char]) -> ShortOptions<'a> {
    let mut out = ShortOptions {
        flags: Vec::new(),
        long_force: false,
        long_dry_run: false,
        positionals: Vec::new(),
    };
    let mut i = 0;
    let mut options_done = false;
    while i < args.len() {
        let tok = args[i].as_str();
        i += 1;
        if options_done {
            out.positionals.push(tok);
            continue;
        }
        if tok == "--" {
            options_done = true;
            continue;
        }
        if let Some(long) = tok.strip_prefix("--") {
            // Only a long option with **no** `=` takes the next token as its value. An
            // explicitly empty value (`--exclude=`, `--push-option=""`) satisfies the option, so
            // the following `-fd` / `--force` is a flag and must stay visible.
            let (name, has_value) = match long.split_once('=') {
                Some((name, _value)) => (name, true),
                None => (long, false),
            };
            match name {
                "force" => out.long_force = true,
                "dry-run" => out.long_dry_run = true,
                _ if VALUE_LONG.contains(&name) && !has_value => i += 1,
                _ => {}
            }
            continue;
        }
        if tok.len() >= 2 && tok.starts_with('-') {
            let letters: Vec<char> = tok.chars().skip(1).collect();
            let mut j = 0;
            while j < letters.len() {
                let letter = letters[j];
                j += 1;
                if value_letters.contains(&letter) {
                    // The rest of this token is the value; a separated value is the next token.
                    if j == letters.len() {
                        i += 1;
                    }
                    break;
                }
                out.flags.push(letter);
            }
            continue;
        }
        out.positionals.push(tok);
    }
    out
}

fn check_git_push(args: &[String]) -> Option<&'static str> {
    // `git push -ofoo` sets a push option, so its `f` is a value, not `--force`. `-o` is the
    // only short push option that takes a value.
    let short = walk_short_options(args, &PUSH_VALUE_SHORT);
    if short.long_force || short.flags.contains(&'f') {
        return Some("git-push-force");
    }
    // A positional refspec starting with '+' forces (`+main`, `+HEAD:main`).
    short
        .positionals
        .iter()
        .any(|tok| tok.starts_with('+') && tok.len() > 1)
        .then_some("git-push-force")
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
    // `-e<pattern>` / `-e <pattern>` / `--exclude` consume a value; `-fd`, `-xfd` and `-nf`
    // stay flag groups. A dry run and a force in the same call is not a destructive clean.
    let short = walk_short_options(args, &CLEAN_VALUE_SHORT);
    let has_force = short.long_force || short.flags.contains(&'f');
    let dry_run = short.long_dry_run || short.flags.contains(&'n');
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

#[cfg(test)]
mod property_tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// An attached option value, including an explicit empty value, leaves
        /// later flags visible. A separated option consumes exactly its value
        /// (5ccd485, e98eafa).
        #[test]
        fn prop_guard_option_values_do_not_consume_adjacent_flags(
            value in "[a-z]{0,12}",
            name in prop::sample::select(vec!["exclude", "push-option", "repo", "receive-pack", "exec"]),
            label in "[a-z]{1,16}",
        ) {
            let attached = vec![format!("--{name}={value}"), "-n".into(), "--".into(), label.clone()];
            let parsed = walk_short_options(&attached, &['e']);
            prop_assert_eq!(parsed.flags, vec!['n']);
            prop_assert_eq!(parsed.positionals, vec![label.as_str()]);

            let separated = vec!["-e".into(), "-n".into(), "-q".into(), label.clone()];
            let parsed = walk_short_options(&separated, &['e']);
            prop_assert_eq!(parsed.flags, vec!['q']);
            prop_assert_eq!(parsed.positionals, vec![label.as_str()]);
        }
    }
}
