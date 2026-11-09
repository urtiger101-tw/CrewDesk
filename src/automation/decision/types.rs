use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Local,
    Auto,
    Luna,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub mode: Mode,
    pub command: Vec<String>,
    pub timeout_ms: u64,
    /// Control model of the optional Responses adapter. Defaults keep the historical
    /// `gpt-6-luna` / `high` contract; the name is validated by `super::validate`.
    pub controller_model: String,
    /// Control-model reasoning effort, independent of the worker effort in `result.effort`.
    pub controller_effort: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Local,
            command: Vec::new(),
            timeout_ms: 5000,
            controller_model: CONTROLLER_MODEL.to_owned(),
            controller_effort: CONTROLLER_EFFORT.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Route,
    Skills,
    Retrieve,
    MemoryRecall,
    MemoryWrite,
    Compress,
    /// Task decomposition for `orchestrator propose`. Not a general CLI decision input.
    Orchestrate,
}

/// Advisory output. `memory_write` never persists a record; compression returns a proposal.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub kind: Kind,
    pub source: String,
    pub result: Value,
    pub confidence: Option<f64>,
    pub reasons: Vec<String>,
    pub cost: Option<Value>,
    pub tokens: Option<Value>,
    pub calls: u64,
    pub latency_ms: u64,
    /// Control-model provenance, set by the adapter host side from the request it actually
    /// sent. Never taken from model text, and never the worker effort inside `result.effort`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Selectable control models of the optional OpenAI Responses adapter.
///
/// `gpt-6-luna` is the documented default and keeps the historical `high` effort. The other
/// three are opt-in selections; nothing is probed and no request is made by validation.
pub const CONTROLLER_MODELS: &[&str] =
    &["gpt-6-luna", "gpt-6.1-sol", "gpt-6.1-terra", "gpt-6-astra"];

/// Reasoning efforts a caller may select for the control model, lowest first.
pub const CONTROLLER_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Default control model and effort, unchanged from the original fixed contract.
pub const CONTROLLER_MODEL: &str = "gpt-6-luna";
pub const CONTROLLER_EFFORT: &str = "high";
pub const CONTROLLER_ENDPOINT: &str = "https://api.openai.com/v1/responses";

/// The selected control model. Rejects anything outside `CONTROLLER_MODELS` so an unknown
/// name can never reach an adapter request or a provenance comparison.
pub fn controller_model(value: &str) -> Result<&str> {
    ensure!(
        CONTROLLER_MODELS.contains(&value),
        "controller_model must be one of {}",
        CONTROLLER_MODELS.join(", ")
    );
    Ok(value)
}

/// The selected control-model effort. Rejects anything outside `CONTROLLER_EFFORTS`.
pub fn controller_effort(value: &str) -> Result<&str> {
    ensure!(
        CONTROLLER_EFFORTS.contains(&value),
        "controller_effort must be one of {}",
        CONTROLLER_EFFORTS.join(", ")
    );
    Ok(value)
}

/// True when the selection is the historical default, which a legacy adapter that reports no
/// controller identity still satisfies.
pub fn is_default_controller(model: &str, effort: &str) -> bool {
    model == CONTROLLER_MODEL && effort == CONTROLLER_EFFORT
}

/// Structured inspectable controller status for non-probing offline inspection by callers/GUI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ControllerStatus {
    pub mode: Mode,
    pub adapter_configured: bool,
    pub adapter_probed: bool,
    pub local_available: bool,
    pub fallback_on_adapter_failure: bool,
    pub fallback_mode: String,
    pub controller_model: String,
    pub controller_effort: String,
    pub controller_default_model: String,
    pub controller_default_effort: String,
    pub is_default: bool,
    pub controller_model_is_default: bool,
    pub controller_effort_is_default: bool,
    pub controller_models: Vec<String>,
    pub controller_efforts: Vec<String>,
    pub controller_endpoint: String,
    pub controller_probed: bool,
    pub worker_effort_field: String,
}

/// Reads controller status from an in-memory configuration or defaults without network I/O.
pub fn controller_status(config: Option<&Config>) -> ControllerStatus {
    let cfg = config.cloned().unwrap_or_default();
    let is_default_model = cfg.controller_model == CONTROLLER_MODEL;
    let is_default_effort = cfg.controller_effort == CONTROLLER_EFFORT;
    let is_default = is_default_model && is_default_effort;
    let fallback_mode = match cfg.mode {
        Mode::Local => "local_rules_offline".into(),
        Mode::Auto => "local_rules_on_failure".into(),
        Mode::Luna => "fail_on_adapter_error".into(),
    };
    ControllerStatus {
        mode: cfg.mode,
        adapter_configured: !cfg.command.is_empty(),
        adapter_probed: false,
        local_available: true,
        fallback_on_adapter_failure: cfg.mode == Mode::Auto,
        fallback_mode,
        controller_model: cfg.controller_model,
        controller_effort: cfg.controller_effort,
        controller_default_model: CONTROLLER_MODEL.into(),
        controller_default_effort: CONTROLLER_EFFORT.into(),
        is_default,
        controller_model_is_default: is_default_model,
        controller_effort_is_default: is_default_effort,
        controller_models: CONTROLLER_MODELS.iter().map(|s| (*s).into()).collect(),
        controller_efforts: CONTROLLER_EFFORTS.iter().map(|s| (*s).into()).collect(),
        controller_endpoint: CONTROLLER_ENDPOINT.into(),
        controller_probed: false,
        worker_effort_field: "result.effort".into(),
    }
}

pub const EFFORTS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
fn efforts() -> Vec<String> {
    ["low", "medium", "high", "xhigh", "max"]
        .map(str::to_owned)
        .to_vec()
}
fn tier() -> u64 {
    1
}
fn window() -> u64 {
    200_000
}
fn limit() -> usize {
    5
}
fn max_skills() -> usize {
    3
}
fn budget() -> u64 {
    4000
}
fn source() -> String {
    "user".into()
}
fn memory_type() -> String {
    "user".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Model {
    pub id: String,
    #[serde(default = "tier")]
    pub tier: u64,
    #[serde(default = "window")]
    pub context_window: u64,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub local: bool,
    #[serde(default = "efforts")]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub strengths: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub kind: String,
    pub command: String,
    #[serde(default)]
    pub failed: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteInput {
    pub task: String,
    pub models: Vec<Model>,
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub context_tokens: u64,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub local_only: bool,
    #[serde(default)]
    pub candidates: Option<Vec<String>>,
}

impl RouteInput {
    pub fn eligible(&self) -> Vec<&Model> {
        let mut models: Vec<_> = self
            .models
            .iter()
            .filter(|m| {
                self.candidates
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&m.id))
                    && u128::from(m.context_window) * 5 >= u128::from(self.context_tokens) * 6
                    && self.requires.iter().all(|cap| m.capabilities.contains(cap))
                    && (!self.local_only || m.local)
            })
            .collect();
        // Equal-tier callers may order models by cost; retain that order.
        models.sort_by_key(|m| m.tier);
        models
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillsInput {
    pub task: String,
    pub catalog: Vec<Skill>,
    #[serde(default = "max_skills")]
    pub max_skills: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Chunk {
    pub id: String,
    pub source: String,
    pub text: String,
    #[serde(default)]
    pub start_line: Option<u64>,
    #[serde(default)]
    pub end_line: Option<u64>,
    #[serde(default)]
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetrieveInput {
    pub query: String,
    pub candidates: Vec<Chunk>,
    #[serde(default = "budget")]
    pub budget_tokens: u64,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    pub id: String,
    #[serde(default = "memory_type")]
    pub r#type: String,
    pub text: String,
    #[serde(default)]
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecallInput {
    pub query: String,
    pub memories: Vec<Memory>,
    #[serde(default = "limit")]
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WriteInput {
    pub observation: String,
    #[serde(default = "source")]
    pub source: String,
    #[serde(default)]
    pub r#type: Option<String>,
    #[serde(default)]
    pub memories: Vec<Memory>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub id: String,
    pub role: String,
    pub text: String,
    pub turn: u64,
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressInput {
    pub window: u64,
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone)]
pub enum Input {
    Route(RouteInput),
    Skills(SkillsInput),
    Retrieve(RetrieveInput),
    Recall(RecallInput),
    Write(WriteInput),
    Compress(CompressInput),
}

fn unique<'a>(values: impl Iterator<Item = &'a str>, field: &str) -> Result<()> {
    let mut seen = HashSet::new();
    for value in values {
        ensure!(
            !value.trim().is_empty() && seen.insert(value),
            "{field} must be nonempty and unique"
        );
    }
    Ok(())
}
fn text(value: &str, field: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{field} must not be empty");
    Ok(())
}
pub fn valid_memory_type(value: &str) -> bool {
    ["user", "feedback", "project", "reference"].contains(&value)
}
fn memories(values: &[Memory]) -> Result<()> {
    unique(values.iter().map(|m| m.id.as_str()), "memory IDs")?;
    for m in values {
        text(&m.text, "memory text")?;
        ensure!(valid_memory_type(&m.r#type), "unknown memory type");
        ensure!(
            m.score.is_none_or(|s| s.is_finite() && s >= 0.0),
            "memory score must be finite and nonnegative"
        );
    }
    Ok(())
}

impl Input {
    /// The general six decision inputs are the only ones this boundary accepts. Task
    /// decomposition has its own validated shape (`orchestrator propose`) because its Plan
    /// fields are owned by the caller template, not by the model.
    pub fn parse(kind: Kind, value: Value) -> Result<Self> {
        ensure!(
            kind != Kind::Orchestrate,
            "orchestrate is not a decision input; use orchestrator propose"
        );
        Ok(match kind {
            Kind::Route => {
                let i: RouteInput = serde_json::from_value(value)?;
                text(&i.task, "task")?;
                unique(i.models.iter().map(|m| m.id.as_str()), "model IDs")?;
                for m in &i.models {
                    ensure!(
                        m.tier > 0 && m.context_window > 0,
                        "model tier/window must be positive"
                    );
                    ensure!(
                        !m.efforts.is_empty()
                            && m.efforts.iter().all(|e| EFFORTS.contains(&e.as_str())),
                        "model efforts must be known and nonempty"
                    );
                }
                for s in &i.steps {
                    ensure!(
                        ["read", "edit", "verify", "exec", "tool"].contains(&s.kind.as_str()),
                        "unknown step kind"
                    );
                }
                if let Some(ids) = &i.candidates {
                    unique(ids.iter().map(String::as_str), "candidate IDs")?;
                    ensure!(
                        ids.iter().all(|id| i.models.iter().any(|m| &m.id == id)),
                        "unknown candidate model"
                    );
                }
                ensure!(!i.eligible().is_empty(), "no eligible model");
                Self::Route(i)
            }
            Kind::Skills => {
                let i: SkillsInput = serde_json::from_value(value)?;
                text(&i.task, "task")?;
                ensure!(i.max_skills > 0, "maxSkills must be positive");
                unique(i.catalog.iter().map(|s| s.name.as_str()), "skill names")?;
                Self::Skills(i)
            }
            Kind::Retrieve => {
                let i: RetrieveInput = serde_json::from_value(value)?;
                text(&i.query, "query")?;
                ensure!(i.budget_tokens > 0, "budgetTokens must be positive");
                unique(i.candidates.iter().map(|c| c.id.as_str()), "chunk IDs")?;
                for c in &i.candidates {
                    text(&c.source, "chunk source")?;
                    ensure!(
                        matches!((c.start_line, c.end_line), (None, None))
                            || matches!((c.start_line, c.end_line), (Some(a),Some(b)) if a > 0 && b >= a),
                        "chunk line range must be positive and ordered"
                    );
                    ensure!(
                        c.score.is_none_or(|s| s.is_finite() && s >= 0.0),
                        "chunk score must be finite and nonnegative"
                    );
                }
                Self::Retrieve(i)
            }
            Kind::MemoryRecall => {
                let i: RecallInput = serde_json::from_value(value)?;
                text(&i.query, "query")?;
                ensure!(i.limit > 0, "limit must be positive");
                memories(&i.memories)?;
                Self::Recall(i)
            }
            Kind::MemoryWrite => {
                let mut i: WriteInput = serde_json::from_value(value)?;
                text(&i.observation, "observation")?;
                ensure!(
                    ["user", "agent", "tool"].contains(&i.source.as_str()),
                    "unknown memory source"
                );
                ensure!(
                    i.r#type.as_deref().is_none_or(valid_memory_type),
                    "unknown memory type"
                );
                memories(&i.memories)?;
                i.dry_run = true;
                Self::Write(i)
            }
            Kind::Compress => {
                let mut i: CompressInput = serde_json::from_value(value)?;
                ensure!(i.window > 0, "window must be positive");
                unique(i.segments.iter().map(|s| s.id.as_str()), "segment IDs")?;
                let mut total = 0u64;
                for s in &mut i.segments {
                    ensure!(
                        ["system", "user", "assistant", "tool"].contains(&s.role.as_str()),
                        "unknown segment role"
                    );
                    let count = *s
                        .tokens
                        .get_or_insert_with(|| super::local::estimate_tokens(&s.text));
                    total = total
                        .checked_add(count)
                        .ok_or_else(|| anyhow::anyhow!("segment token total overflow"))?;
                }
                Self::Compress(i)
            }
            Kind::Orchestrate => unreachable!("orchestrate is rejected above"),
        })
    }

    pub fn value(&self) -> Result<Value> {
        Ok(match self {
            Self::Route(i) => serde_json::to_value(i)?,
            Self::Skills(i) => serde_json::to_value(i)?,
            Self::Retrieve(i) => serde_json::to_value(i)?,
            Self::Recall(i) => serde_json::to_value(i)?,
            Self::Write(i) => serde_json::to_value(i)?,
            Self::Compress(i) => serde_json::to_value(i)?,
        })
    }
}
