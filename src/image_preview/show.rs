//! `image show` CLI and MCP entry point.
use super::MAX_FILE_BYTES;
use super::cli::send_preview;
use super::codec::clean_title;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Parsed `crewdesk-hub image show` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageShowSpec {
    pub pane: usize,
    pub file_path: PathBuf,
    pub title: Option<String>,
}

fn split_option(arg: &str) -> (&str, Option<&str>) {
    arg.split_once('=')
        .map_or((arg, None), |(k, v)| (k, Some(v)))
}

/// Parse `image show PATH [--pane pN] [--title T]`. `current` is the pane from
/// `CREWDESK_PANE_ID`; it is the default target and a different `--pane` is rejected.
/// A relative PATH is resolved against `cwd`.
pub fn parse_show_cli(
    args: &[String],
    current: Option<usize>,
    cwd: Option<&Path>,
) -> Result<ImageShowSpec, String> {
    let mut pane_opt = None;
    let mut title_opt: Option<String> = None;
    let mut path_opt: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        i += 1;
        if !arg.starts_with("--") {
            if path_opt.is_some() {
                return Err(format!("unexpected extra argument: {arg}"));
            }
            path_opt = Some(PathBuf::from(arg));
            continue;
        }
        let (key, inline) = split_option(arg);
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args
                    .get(i)
                    .ok_or_else(|| format!("missing value for {key}"))?;
                i += 1;
                v.as_str()
            }
        };
        match key {
            "--pane" => {
                if pane_opt.is_some() {
                    return Err("duplicate option: --pane".into());
                }
                pane_opt = Some(
                    crate::api::parse_pane_id(value)
                        .ok_or_else(|| "--pane must be a pane ID such as p1".to_string())?,
                );
            }
            "--title" => {
                if title_opt.is_some() {
                    return Err("duplicate option: --title".into());
                }
                title_opt = Some(value.to_string());
            }
            _ => return Err(format!("unknown option: {key}")),
        }
    }
    let path =
        path_opt.ok_or_else(|| "usage: image show PATH [--pane pN] [--title T]".to_string())?;
    let file_path = if path.is_absolute() {
        path
    } else {
        cwd.ok_or_else(|| "cannot resolve a relative path without a working directory".to_string())?
            .join(path)
    };
    let meta = std::fs::metadata(&file_path)
        .map_err(|e| format!("cannot read file {}: {e}", file_path.display()))?;
    if !meta.is_file() {
        return Err("path must be a regular file".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err("file exceeds 32 MiB limit".into());
    }
    let current_pane = current
        .ok_or_else(|| "run from the source pane; CREWDESK_PANE_ID is not set".to_string())?;
    if let Some(target_pane) = pane_opt
        && target_pane != current_pane
    {
        return Err("run from the source pane; --pane must equal CREWDESK_PANE_ID".into());
    }
    let title = title_opt
        .as_deref()
        .and_then(clean_title)
        .or_else(|| default_title(&file_path));
    Ok(ImageShowSpec {
        pane: current_pane,
        file_path,
        title,
    })
}

/// The caption a preview gets without an explicit title: the cleaned file name.
pub fn default_title(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(clean_title)
}

fn current_pane_from_env() -> Option<usize> {
    crate::brand::env_var("PANE_ID")
        .ok()
        .and_then(|v| crate::api::parse_pane_id(&v))
}

/// Send a spec to the daemon: re-encode, embed the title, and store it for the GUI float.
pub fn show_spec(spec: &ImageShowSpec) -> anyhow::Result<serde_json::Value> {
    let sent = send_preview(
        spec.pane,
        &spec.file_path,
        spec.title.as_deref(),
        crate::integrations::query,
    )?;
    Ok(sent.reply)
}

/// Show `path` in a floating image card over `pane` (for example `"p3"`). The pane must be
/// the caller's own (`CREWDESK_PANE_ID`); `title` defaults to the file name. Shared by the
/// `image show` CLI and the MCP tool.
pub fn show_for_pane(
    pane: &str,
    path: &Path,
    title: Option<&str>,
) -> anyhow::Result<serde_json::Value> {
    let mut args = vec![
        "--pane".to_string(),
        pane.to_string(),
        path.to_string_lossy().into_owned(),
    ];
    if let Some(title) = title {
        args.push("--title".into());
        args.push(title.to_string());
    }
    let cwd = std::env::current_dir().ok();
    let spec = parse_show_cli(&args, current_pane_from_env(), cwd.as_deref())
        .map_err(|e| anyhow::anyhow!(e))?;
    show_spec(&spec)
}

/// `crewdesk-hub image show PATH [--pane pN] [--title T]`. Same output and exit codes as
/// `run_cli`: 0 shown, 2 bad arguments, 1 daemon or image failure. `args` follow `show`.
pub fn run_show_cli(args: &[String]) -> anyhow::Result<i32> {
    let cwd = std::env::current_dir().ok();
    let spec = match parse_show_cli(args, current_pane_from_env(), cwd.as_deref()) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("crewdesk-hub image show: {err}");
            return Ok(2);
        }
    };
    match show_spec(&spec) {
        Ok(value) => {
            println!("{}", json!({ "result": value }));
            Ok(0)
        }
        Err(error) => {
            eprintln!("{}", json!({ "error": error.to_string() }));
            Ok(1)
        }
    }
}
