//! `image-preview` CLI: argument parsing and sending a prepared preview to the hub.
use super::codec::prepare_preview_capped;
use super::{LEGACY_MAX_EDGE, MAX_FILE_BYTES, MAX_PREVIEW_DIMENSION};
use crate::api::ApiError;
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePreviewCliSpec {
    pub pane: usize,
    pub file_path: PathBuf,
}

pub fn parse_cli(args: &[String], current: Option<usize>) -> Result<ImagePreviewCliSpec, String> {
    let mut pane_opt = None;
    let mut file_opt = None;
    let mut i = 0;
    while i < args.len() {
        let (key, inline) = args[i]
            .split_once('=')
            .map_or((args[i].as_str(), None), |(k, v)| (k, Some(v)));
        i += 1;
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
                let pid = crate::api::parse_pane_id(value)
                    .ok_or_else(|| "--pane must be a pane ID such as p1".to_string())?;
                pane_opt = Some(pid);
            }
            "--file" => {
                if file_opt.is_some() {
                    return Err("duplicate option: --file".into());
                }
                file_opt = Some(PathBuf::from(value));
            }
            _ => return Err(format!("unknown option: {key}")),
        }
    }

    let file_path = file_opt.ok_or_else(|| "--file is required".to_string())?;
    if !file_path.is_absolute() {
        return Err("path must be absolute".into());
    }
    let is_png = file_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    if !is_png {
        return Err("file must be a .png".into());
    }
    let meta = std::fs::metadata(&file_path)
        .map_err(|e| format!("cannot read file {}: {e}", file_path.display()))?;
    if !meta.is_file() {
        return Err("file must be a regular file".into());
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
    Ok(ImagePreviewCliSpec {
        pane: current_pane,
        file_path,
    })
}

/// A preview the hub accepted: the sent size and the hub's reply.
#[derive(Debug)]
pub struct SentPreview {
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub reply: serde_json::Value,
}

/// Why `send_preview` failed: the file could not be prepared, or the hub refused it.
#[derive(Debug)]
pub enum SendPreviewError {
    Prepare(String),
    Hub(ApiError),
}

impl From<SendPreviewError> for anyhow::Error {
    fn from(error: SendPreviewError) -> Self {
        match error {
            SendPreviewError::Prepare(message) => anyhow::anyhow!(message),
            SendPreviewError::Hub(error) => error.into(),
        }
    }
}

/// An older hub (limited to `LEGACY_MAX_EDGE`) refused the preview for its size.
fn rejected_dimensions(error: &ApiError) -> bool {
    error.code == "invalid_argument" && error.message.contains("dimensions out of bounds")
}

/// Prepare `path` for `pane` and send it with `send`. If the hub rejects the dimensions
/// of a preview longer than `LEGACY_MAX_EDGE`, retry once at that edge.
pub fn send_preview(
    pane: usize,
    path: &Path,
    title: Option<&str>,
    mut send: impl FnMut(crate::api::Request) -> Result<serde_json::Value, ApiError>,
) -> Result<SentPreview, SendPreviewError> {
    let mut max_edge = MAX_PREVIEW_DIMENSION;
    loop {
        let prepared =
            prepare_preview_capped(path, title, max_edge).map_err(SendPreviewError::Prepare)?;
        let (width, height, bytes) = (prepared.width, prepared.height, prepared.png.len());
        let request = crate::api::Request::ImagePreview {
            pane,
            key: prepared.key,
            png: prepared.png,
            w: width,
            h: height,
            sha256: prepared.sha256,
        };
        match send(request) {
            Ok(reply) => {
                return Ok(SentPreview {
                    width,
                    height,
                    bytes,
                    reply,
                });
            }
            Err(error)
                if max_edge > LEGACY_MAX_EDGE
                    && width.max(height) > LEGACY_MAX_EDGE
                    && rejected_dimensions(&error) =>
            {
                max_edge = LEGACY_MAX_EDGE;
            }
            Err(error) => return Err(SendPreviewError::Hub(error)),
        }
    }
}

pub fn run_cli(args: &[String], current: Option<usize>) -> anyhow::Result<i32> {
    let spec = match parse_cli(args, current) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("crewdesk-hub integration: {err}");
            return Ok(2);
        }
    };
    match send_preview(spec.pane, &spec.file_path, None, crate::integrations::query) {
        Ok(sent) => {
            println!("{}", json!({ "result": sent.reply }));
            Ok(0)
        }
        Err(SendPreviewError::Prepare(err)) => {
            eprintln!("{}", json!({ "error": err }));
            Ok(1)
        }
        Err(SendPreviewError::Hub(error)) => {
            eprintln!("{}", json!({ "error": error }));
            Ok(1)
        }
    }
}
