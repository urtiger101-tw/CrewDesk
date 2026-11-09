//! Optional advisory decisions, with a dependency-free and offline default.
mod local;
mod types;
pub use types::{
    CONTROLLER_EFFORT, CONTROLLER_EFFORTS, CONTROLLER_ENDPOINT, CONTROLLER_MODEL,
    CONTROLLER_MODELS, Config, ControllerStatus, Decision, Kind, Mode, controller_status,
};

/// Reads controller status from an optional path; returns offline defaults if None.
pub fn controller_status_from_path(path: Option<&Path>) -> Result<ControllerStatus> {
    if let Some(path) = path {
        let bytes =
            std::fs::read(path).with_context(|| format!("read config {}", path.display()))?;
        let config: Config = serde_json::from_slice(&bytes).context("invalid config JSON")?;
        validate(&config)?;
        Ok(controller_status(Some(&config)))
    } else {
        Ok(controller_status(None))
    }
}

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};
use types::*;

pub fn validate(config: &Config) -> Result<()> {
    ensure!(
        config.timeout_ms > 0,
        "decision timeout_ms must be positive"
    );
    ensure!(
        Instant::now()
            .checked_add(Duration::from_millis(config.timeout_ms))
            .is_some(),
        "decision timeout_ms is too large"
    );
    ensure!(
        config.command.first().is_none_or(|s| !s.trim().is_empty()),
        "decision command executable must not be empty"
    );
    // Reject an unsupported controller selection before any adapter process exists, so the
    // name can never travel in a request or masquerade as verified provenance.
    types::controller_model(&config.controller_model)?;
    types::controller_effort(&config.controller_effort)?;
    Ok(())
}

/// The validated `(model, effort)` control selection of a config. Callers that build their own
/// adapter request (the planner) must include it so the adapter can honour it.
pub(crate) fn controller_selection(config: &Config) -> Result<(&str, &str)> {
    Ok((
        types::controller_model(&config.controller_model)?,
        types::controller_effort(&config.controller_effort)?,
    ))
}

/// Validate unknown input once, then ask the configured adapter or use local rules.
/// An adapter receives `{kind,input,mode}` as JSON on stdin and emits one Decision.
pub fn decide(config: &Config, kind: Kind, input: Value, cwd: &Path) -> Result<Decision> {
    validate(config)?;
    let input = Input::parse(kind, input).context("invalid decision input")?;
    let started = Instant::now();
    let mut error = None;
    // A suspected secret is already enough to decide "skip". Keep it out of
    // adapter stdin and every free-form response field, including reasons/errors.
    let secret_observation = matches!(&input, Input::Write(i) if local::secret(&i.observation));
    ensure!(
        config.mode != Mode::Luna || !secret_observation,
        "secret observation is rejected before calling the Luna adapter"
    );
    if config.mode == Mode::Auto && secret_observation {
        error = Some("secret observation skipped before calling the Luna adapter".into());
    } else if config.mode != Mode::Local {
        match external(config, kind, &input, cwd) {
            Ok(decision) => return Ok(decision),
            Err(failure) if config.mode == Mode::Auto => error = Some(format!("{failure:#}")),
            Err(failure) => return Err(failure),
        }
    }
    let (result, reasons) = local::result(&input);
    Ok(Decision {
        kind,
        source: "rules".into(),
        result,
        confidence: None,
        reasons,
        cost: None,
        tokens: None,
        calls: 0,
        latency_ms: started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
        controller_model: None,
        controller_effort: None,
        error,
    })
}

fn external(config: &Config, kind: Kind, input: &Input, cwd: &Path) -> Result<Decision> {
    let (model, effort) = controller_selection(config)?;
    let request = serde_json::to_vec(&json!({
        "kind": kind,
        "input": input.value()?,
        "mode": config.mode,
        "controller": {"model": model, "effort": effort},
    }))?;
    let decision = exchange(config, kind, &request, cwd)?;
    validate_result(input, decision.result.clone()).context("invalid decision adapter result")?;
    Ok(decision)
}

/// Sends one adapter request and validates only the untrusted envelope. Callers that own a
/// different result contract (the planner) validate `result` themselves.
pub(crate) fn exchange(
    config: &Config,
    kind: Kind,
    request: &[u8],
    cwd: &Path,
) -> Result<Decision> {
    ensure!(
        !config.command.is_empty(),
        "Luna adapter command is not configured; using local rules requires local or auto mode"
    );
    let output = super::process::run(&config.command, cwd, Some(request), config.timeout_ms)
        .context("run decision adapter")?;
    // Adapter stderr may repeat task text or credentials; do not copy it into durable output.
    ensure!(
        output.status.success(),
        "decision adapter failed with {}",
        output.status
    );
    let decision: Decision = serde_json::from_slice(&output.stdout)
        .context("decision adapter returned malformed JSON")?;
    ensure!(
        decision.kind == kind,
        "decision adapter returned the wrong kind"
    );
    ensure!(
        ["rules", "settled", "luna", "luna+rules"].contains(&decision.source.as_str()),
        "unknown decision source"
    );
    probability(decision.confidence)?;
    if let Some(cost) = &decision.cost {
        ensure!(
            cost.as_f64().is_some_and(|v| v.is_finite() && v >= 0.0),
            "invalid decision cost"
        );
    }
    if let Some(tokens) = &decision.tokens {
        ensure!(
            tokens.is_object(),
            "decision tokens must be an object or null"
        );
    }
    provenance(&decision, config).context("invalid controller provenance")?;
    Ok(decision)
}

/// The controller identity is trusted only as host-reported metadata: it must describe the
/// control model the caller actually selected, and cannot be inferred from the worker effort
/// inside `result.effort`.
///
/// A legacy adapter that reports no identity stays compatible for the historical default
/// selection, but a non-default selection must never be silently ignored: omitting the identity
/// there is an error, because the caller paid for a model it cannot confirm.
fn provenance(decision: &Decision, config: &Config) -> Result<()> {
    let (model, effort) = controller_selection(config)?;
    match (&decision.controller_model, &decision.controller_effort) {
        (None, None) => {
            ensure!(
                types::is_default_controller(model, effort),
                "decision adapter did not report controller provenance for the selected \
                 {model} at {effort}; a non-default controller selection cannot be confirmed"
            );
            Ok(())
        }
        (Some(reported_model), Some(reported_effort)) => {
            ensure!(
                reported_model == model && reported_effort == effort,
                "decision adapter claimed an unexpected control model or effort"
            );
            ensure!(
                decision.calls >= 1,
                "controller provenance requires at least one adapter API call"
            );
            Ok(())
        }
        _ => anyhow::bail!("controller provenance requires both model and effort"),
    }
}

fn probability(value: Option<f64>) -> Result<()> {
    ensure!(
        value.is_none_or(|p| p.is_finite() && (0.0..=1.0).contains(&p)),
        "probability must be between zero and one"
    );
    Ok(())
}
fn unique<'a>(values: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = HashSet::new();
    for id in values {
        ensure!(seen.insert(id), "duplicate result ID");
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RouteResult {
    model: String,
    effort: String,
    fallback_chain: Vec<String>,
    model_probabilities: Option<BTreeMap<String, f64>>,
    effort_probabilities: Option<BTreeMap<String, f64>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedSkill {
    name: String,
    path: Option<String>,
    probability: Option<f64>,
    reason: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillsResult {
    selected: Vec<SelectedSkill>,
    considered: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SelectedChunk {
    id: String,
    source: String,
    text: String,
    start_line: Option<u64>,
    end_line: Option<u64>,
    probability: Option<f64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetrieveResult {
    needed: bool,
    chunks: Vec<SelectedChunk>,
    tokens: u64,
    considered: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedMemory {
    id: String,
    r#type: String,
    text: String,
    probability: Option<f64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecallResult {
    memories: Vec<SelectedMemory>,
    considered: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriteResult {
    action: String,
    r#type: String,
    target_id: Option<String>,
    text: Option<String>,
    applied: bool,
    memory: Option<Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompressResult {
    compact: bool,
    actions: BTreeMap<String, String>,
    segments: Option<Vec<Segment>>,
    tokens_before: u64,
    tokens_after: u64,
    ratio_after: f64,
}

fn validate_result(input: &Input, value: Value) -> Result<()> {
    match input {
        Input::Route(i) => {
            let r: RouteResult = serde_json::from_value(value)?;
            let eligible = i.eligible();
            let model = eligible
                .iter()
                .find(|m| m.id == r.model)
                .context("adapter selected an unknown or ineligible model")?;
            ensure!(
                model.efforts.contains(&r.effort),
                "adapter selected an unsupported effort"
            );
            unique(r.fallback_chain.iter().map(String::as_str))?;
            ensure!(
                r.fallback_chain
                    .iter()
                    .all(|id| eligible.iter().any(|m| &m.id == id && m.tier > model.tier)),
                "unknown or ineligible fallback model"
            );
            if let Some(probs) = r.model_probabilities {
                for (id, p) in probs {
                    ensure!(
                        eligible.iter().any(|m| m.id == id),
                        "unknown probability model"
                    );
                    probability(Some(p))?;
                }
            }
            if let Some(probs) = r.effort_probabilities {
                for (effort, p) in probs {
                    ensure!(
                        EFFORTS.contains(&effort.as_str()),
                        "unknown probability effort"
                    );
                    probability(Some(p))?;
                }
            }
        }
        Input::Skills(i) => {
            let r: SkillsResult = serde_json::from_value(value)?;
            ensure!(
                r.selected.len() <= i.max_skills && r.considered <= i.catalog.len(),
                "skill count exceeds input limits"
            );
            unique(r.selected.iter().map(|s| s.name.as_str()))?;
            for s in r.selected {
                let original = i
                    .catalog
                    .iter()
                    .find(|c| c.name == s.name)
                    .context("adapter invented a skill")?;
                ensure!(s.path == original.path, "adapter changed skill path");
                probability(s.probability)?;
                ensure!(!s.reason.trim().is_empty(), "empty skill reason");
            }
        }
        Input::Retrieve(i) => {
            let r: RetrieveResult = serde_json::from_value(value)?;
            ensure!(
                r.tokens <= i.budget_tokens && r.considered <= i.candidates.len(),
                "retrieval exceeds input limits"
            );
            ensure!(
                r.needed || r.chunks.is_empty(),
                "retrieval returned chunks while not needed"
            );
            unique(r.chunks.iter().map(|c| c.id.as_str()))?;
            let mut tokens = 0u64;
            for c in r.chunks {
                let original = i
                    .candidates
                    .iter()
                    .find(|x| x.id == c.id)
                    .context("adapter invented a chunk")?;
                ensure!(
                    c.source == original.source
                        && c.text == original.text
                        && c.start_line == original.start_line
                        && c.end_line == original.end_line,
                    "adapter changed a chunk"
                );
                probability(c.probability)?;
                tokens = tokens
                    .checked_add(local::estimate_tokens(&c.text))
                    .context("retrieval tokens overflow")?;
            }
            ensure!(
                tokens <= i.budget_tokens,
                "retrieved text exceeds token budget"
            );
            ensure!(r.tokens >= tokens, "adapter understated retrieval tokens");
        }
        Input::Recall(i) => {
            let r: RecallResult = serde_json::from_value(value)?;
            ensure!(
                r.memories.len() <= i.limit && r.considered <= i.memories.len(),
                "memory count exceeds input limits"
            );
            unique(r.memories.iter().map(|m| m.id.as_str()))?;
            for m in r.memories {
                let original = i
                    .memories
                    .iter()
                    .find(|x| x.id == m.id)
                    .context("adapter invented a memory")?;
                ensure!(
                    m.text == original.text && m.r#type == original.r#type,
                    "adapter changed memory text/type"
                );
                probability(m.probability)?;
            }
        }
        Input::Write(i) => {
            let r: WriteResult = serde_json::from_value(value)?;
            ensure!(
                ["skip", "save_new", "update"].contains(&r.action.as_str())
                    && valid_memory_type(&r.r#type),
                "unknown memory action/type"
            );
            ensure!(
                !r.applied && r.memory.is_none(),
                "decision adapter must never persist memory"
            );
            ensure!(
                r.text.as_deref().is_none_or(|s| s == i.observation.trim()),
                "adapter changed observation text"
            );
            ensure!(
                !local::secret(&i.observation) || r.text.is_none(),
                "secret observation must not be returned"
            );
            if r.action == "update" {
                ensure!(
                    r.target_id
                        .as_ref()
                        .is_some_and(|id| i.memories.iter().any(|m| &m.id == id)),
                    "adapter invented memory update target"
                );
            } else {
                ensure!(r.target_id.is_none(), "unexpected memory target");
            }
            ensure!(
                r.action == "skip" || (r.text.is_some() && !local::secret(&i.observation)),
                "secret/empty observation cannot be saved"
            );
        }
        Input::Compress(i) => {
            let r: CompressResult = serde_json::from_value(value)?;
            let before: u64 = i.segments.iter().map(|s| s.tokens.unwrap()).sum();
            ensure!(
                r.tokens_before == before
                    && r.tokens_after <= before
                    && r.ratio_after.is_finite()
                    && (r.ratio_after - r.tokens_after as f64 / i.window as f64).abs() < 1e-9,
                "invalid compression accounting"
            );
            let newest = i.segments.iter().map(|s| s.turn).max().unwrap_or(0);
            for (id, action) in &r.actions {
                let original = i
                    .segments
                    .iter()
                    .find(|s| &s.id == id)
                    .context("adapter invented a segment")?;
                ensure!(
                    ["keep", "summarize", "drop"].contains(&action.as_str()),
                    "unknown compression action"
                );
                ensure!(
                    action == "keep"
                        || (!original.pinned
                            && original.role != "system"
                            && newest.saturating_sub(original.turn) >= 2),
                    "adapter changed protected/recent segment"
                );
            }
            if !r.compact {
                ensure!(
                    r.actions.is_empty() && r.segments.is_none() && r.tokens_after == before,
                    "noncompaction must preserve context"
                );
            } else {
                let segments = r
                    .segments
                    .context("compaction must return proposed segments")?;
                unique(segments.iter().map(|s| s.id.as_str()))?;
                let expected: Vec<_> = i
                    .segments
                    .iter()
                    .filter(|s| r.actions.get(&s.id).is_none_or(|a| a != "drop"))
                    .collect();
                ensure!(
                    segments.len() == expected.len(),
                    "compaction changed segment membership"
                );
                let mut after = 0u64;
                for (s, original) in segments.iter().zip(expected) {
                    ensure!(
                        s.id == original.id
                            && s.role == original.role
                            && s.turn == original.turn
                            && s.pinned == original.pinned,
                        "compaction changed segment identity/order"
                    );
                    if r.actions.get(&s.id).is_none_or(|a| a == "keep") {
                        ensure!(s == original, "compaction changed kept text");
                    } else {
                        ensure!(
                            s.tokens.is_some_and(|n| n <= original.tokens.unwrap()
                                && n >= local::estimate_tokens(&s.text))
                                && local::estimate_tokens(&s.text) <= original.tokens.unwrap(),
                            "invalid summary token estimate or context growth"
                        );
                    }
                    after = after
                        .checked_add(s.tokens.context("compaction missing token count")?)
                        .context("compaction tokens overflow")?;
                }
                ensure!(
                    after == r.tokens_after,
                    "compaction token count disagrees with proposed segments"
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod controller_tests;
#[cfg(test)]
mod tests;
