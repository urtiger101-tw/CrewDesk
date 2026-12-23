//! Resolve relative paths in the caller, not in the detached server.
use super::{ApiRequest, HELP, Request};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn parse(sub: &str, args: &[String]) -> Result<ApiRequest, String> {
    let allowed: &[&str] = match sub {
        "list" => &["repo", "cwd"],
        "create" => &[
            "repo", "cwd", "path", "branch", "base", "name", "label", "focus", "no-focus",
            "no-open", "command", "profile", "account",
        ],
        "open" => &[
            "repo", "cwd", "path", "branch", "name", "label", "focus", "no-focus",
        ],
        "remove" => &[
            "repo",
            "cwd",
            "path",
            "discard-build-output",
            "delete-merged-branch",
        ],
        _ => return Err(HELP.into()),
    };
    let opts = options(args, allowed)?;
    let repo = absolute(one_of(&opts, "repo", "cwd")?.unwrap_or("."))?;
    let name = one_of(&opts, "name", "label")?.map(str::to_string);
    super::validate_name(name.as_deref()).map_err(|e| e.message)?;
    if opts.contains_key("focus") && opts.contains_key("no-focus") {
        return Err("use only one of --focus and --no-focus".into());
    }
    let focus = opts.contains_key("focus");
    if opts.contains_key("command") && opts.contains_key("profile") {
        return Err("use only one of --command and --profile".into());
    }
    if opts.contains_key("no-open")
        && ["command", "profile", "account"]
            .iter()
            .any(|key| opts.contains_key(*key))
    {
        return Err("--command, --profile and --account cannot be used with --no-open".into());
    }
    let req = match sub {
        "list" => Request::List { repo },
        "create" => Request::Create {
            repo,
            path: absolute(required(&opts, "path")?)?,
            branch: required(&opts, "branch")?.to_string(),
            base: opts.get("base").cloned(),
            name,
            focus,
            open: !opts.contains_key("no-open"),
            command: opts.get("command").cloned(),
            profile: opts.get("profile").cloned(),
            account: opts.get("account").cloned(),
        },
        "open" => {
            let (path, branch) = (opts.get("path"), opts.get("branch").cloned());
            if path.is_some() == branch.is_some() {
                return Err("worktree open requires exactly one of --path and --branch".into());
            }
            Request::Open {
                repo,
                path: path.map(|p| absolute(p)).transpose()?,
                branch,
                name,
                focus,
            }
        }
        "remove" => Request::Remove {
            repo,
            path: absolute(required(&opts, "path")?)?,
            discard_build_output: opts.contains_key("discard-build-output"),
            delete_merged_branch: opts.contains_key("delete-merged-branch"),
        },
        _ => unreachable!(),
    };
    Ok(ApiRequest::Worktree(req))
}
fn required<'a>(opts: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, String> {
    opts.get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("missing --{key}"))
}
fn one_of<'a>(
    opts: &'a BTreeMap<String, String>,
    a: &str,
    b: &str,
) -> Result<Option<&'a str>, String> {
    if opts.contains_key(a) && opts.contains_key(b) {
        return Err(format!("use only one of --{a} and --{b}"));
    }
    Ok(opts.get(a).or_else(|| opts.get(b)).map(String::as_str))
}
fn absolute(value: &str) -> Result<String, String> {
    if value.is_empty() || value.contains('\0') {
        return Err("path must not be empty or contain NUL".into());
    }
    let path = Path::new(value);
    let path: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("cannot resolve current directory: {e}"))?
            .join(path)
    };
    path.into_os_string()
        .into_string()
        .map_err(|_| "path must be valid UTF-8".into())
}
fn options(args: &[String], allowed: &[&str]) -> Result<BTreeMap<String, String>, String> {
    let mut opts = BTreeMap::new();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if crate::api::cli::is_help_flag(arg) {
            return Err(crate::api::cli::HELP.into());
        }
        let body = arg
            .strip_prefix("--")
            .ok_or_else(|| format!("unexpected argument: {arg}"))?;
        let (key, inline) = body
            .split_once('=')
            .map_or((body, None), |(k, v)| (k, Some(v)));
        if !allowed.contains(&key) {
            return Err(format!("unknown option: --{key}"));
        }
        if opts.contains_key(key) {
            return Err(format!("duplicate option: --{key}"));
        }
        i += 1;
        let flag = matches!(
            key,
            "focus" | "no-focus" | "no-open" | "discard-build-output" | "delete-merged-branch"
        );
        let value = if flag {
            if inline.is_some() {
                return Err(format!("--{key} takes no value"));
            }
            String::new()
        } else if let Some(value) = inline {
            value.to_string()
        } else {
            let value = args
                .get(i)
                .filter(|s| !s.starts_with("--"))
                .ok_or_else(|| format!("missing value for --{key}"))?;
            i += 1;
            value.clone()
        };
        if !flag && (value.is_empty() || value.contains('\0')) {
            return Err(format!("--{key} must not be empty or contain NUL"));
        }
        opts.insert(key.to_string(), value);
    }
    Ok(opts)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn paths_are_absolutized_and_names_preserved() {
        let r = parse(
            "create",
            &args(&[
                "--path",
                "work tree 中文",
                "--branch",
                "feat/test",
                "--name",
                "my worker",
                "--no-open",
            ]),
        )
        .unwrap();
        let ApiRequest::Worktree(Request::Create {
            path, name, open, ..
        }) = r
        else {
            panic!()
        };
        assert!(Path::new(&path).is_absolute());
        assert!(path.ends_with("work tree 中文"));
        assert_eq!(name.as_deref(), Some("my worker"));
        assert!(!open);
    }
    #[test]
    fn rejects_ambiguous_options_and_unsafe_shape() {
        for words in [
            vec!["--path", "a", "--path", "b"],
            vec!["--path", "a", "--branch", "b"],
            vec!["--path", "a", "--repo", "a", "--cwd", "b"],
            vec!["--path", "a", "--focus", "--no-focus"],
            vec!["--path", "a", "--focus=true"],
            vec!["--path", "a", "--name", "bad\nname"],
        ] {
            assert!(parse("open", &args(&words)).is_err(), "{words:?}");
        }
        assert!(parse("remove", &args(&["--path", "a", "--force"])).is_err());
    }
    #[test]
    fn opt_in_flags_parse_and_default_off() {
        let remove = |words: &[&str]| match parse("remove", &args(words)) {
            Ok(ApiRequest::Worktree(Request::Remove {
                discard_build_output,
                delete_merged_branch,
                ..
            })) => (discard_build_output, delete_merged_branch),
            other => panic!("{other:?}"),
        };
        assert_eq!(remove(&["--path", "a"]), (false, false));
        assert_eq!(
            remove(&[
                "--path",
                "a",
                "--discard-build-output",
                "--delete-merged-branch"
            ]),
            (true, true)
        );
        let create = parse(
            "create",
            &args(&[
                "--path",
                "a",
                "--branch",
                "b",
                "--command=codex --yolo",
                "--account",
                "work",
            ]),
        )
        .unwrap();
        let ApiRequest::Worktree(Request::Create {
            command,
            profile,
            account,
            ..
        }) = create
        else {
            panic!()
        };
        assert_eq!(command.as_deref(), Some("codex --yolo"));
        assert_eq!(profile, None);
        assert_eq!(account.as_deref(), Some("work"));
        for words in [
            vec!["--command", "a", "--profile", "b"],
            vec!["--command", "a", "--no-open"],
            vec!["--account", "a", "--no-open"],
            vec!["--command", ""],
        ] {
            let mut full = vec!["--path", "a", "--branch", "b"];
            full.extend(words);
            assert!(parse("create", &args(&full)).is_err(), "{full:?}");
        }
        assert!(
            parse(
                "remove",
                &args(&["--path", "a", "--discard-build-output=1"])
            )
            .is_err()
        );
        assert!(parse("open", &args(&["--path", "a", "--command", "x"])).is_err());
    }
    #[test]
    fn default_requests_keep_their_old_wire_shape() {
        let request = Request::Remove {
            repo: "r".into(),
            path: "p".into(),
            discard_build_output: false,
            delete_merged_branch: false,
        };
        let wire = serde_json::json!({"Remove": {"repo": "r", "path": "p"}});
        assert_eq!(serde_json::to_value(&request).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), request);
    }
}
