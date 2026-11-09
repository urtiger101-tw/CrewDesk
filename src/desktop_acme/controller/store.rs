//! The controller's files under the CrewDesk home: configuration, approved agents and the
//! pointer to the current plan. Reading them never contacts a model.
use super::{
    AgentEntry, ERROR_CHARS, MAX_AGENTS, MAX_FILE_BYTES, MAX_MESSAGES, MESSAGE_CHARS, MessageRow,
    StatusView, SummaryView,
};
use crate::api::clean_text;
use crate::automation::decision::{self, Config, Mode};
use crate::automation::orchestrator::{Agent, PlanSummary, inspect_plan_state};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Everything this dialog stores, under `<crewdesk home>/controller`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct Store {
    pub(super) dir: PathBuf,
}

impl Store {
    pub(in super::super) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub(super) fn locate() -> anyhow::Result<Self> {
        Ok(Self::new(crate::brand::paths()?.home.join("controller")))
    }

    pub(super) fn config(&self) -> PathBuf {
        self.dir.join("config.json")
    }

    pub(super) fn agents(&self) -> PathBuf {
        self.dir.join("agents.json")
    }

    pub(super) fn pointer(&self) -> PathBuf {
        self.dir.join("current-plan.txt")
    }

    pub(super) fn new_plan(&self) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        self.dir.join(format!("plan-{stamp}.json"))
    }
}

pub(in super::super) fn bounded(text: &str, limit: usize) -> String {
    clean_text(text, limit).unwrap_or_default()
}

pub(in super::super) fn describe(error: &anyhow::Error) -> String {
    bounded(&format!("{error:#}"), ERROR_CHARS)
}

/// A bounded read. `None` means the file does not exist, which is a normal state here.
pub(in super::super) fn read_small(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(bounded(&error.to_string(), ERROR_CHARS)),
    };
    if meta.len() > MAX_FILE_BYTES {
        return Err("file is too large".into());
    }
    std::fs::read(path)
        .map(Some)
        .map_err(|error| bounded(&error.to_string(), ERROR_CHARS))
}

/// Missing means defaults. An invalid file is refused, never replaced by another model.
pub(in super::super) fn read_config(store: &Store) -> Result<Option<Config>, String> {
    let Some(bytes) = read_small(&store.config())? else {
        return Ok(None);
    };
    let config: Config = serde_json::from_slice(&bytes)
        .map_err(|error| bounded(&format!("invalid JSON: {error}"), ERROR_CHARS))?;
    decision::validate(&config).map_err(|error| describe(&error))?;
    Ok(Some(config))
}

pub(in super::super) fn status_view(config: Option<&Config>) -> StatusView {
    let status = decision::controller_status(config);
    StatusView {
        mode: match status.mode {
            Mode::Local => "local",
            Mode::Auto => "auto",
            Mode::Luna => "luna",
        }
        .to_owned(),
        adapter_configured: status.adapter_configured,
        model: status.controller_model,
        effort: status.controller_effort,
        models: status.controller_models,
        efforts: status.controller_efforts,
    }
}

pub(in super::super) fn read_agents(store: &Store) -> Result<Vec<Agent>, String> {
    let Some(bytes) = read_small(&store.agents())? else {
        return Ok(Vec::new());
    };
    let agents: Vec<Agent> = serde_json::from_slice(&bytes)
        .map_err(|error| bounded(&format!("invalid JSON: {error}"), ERROR_CHARS))?;
    if agents.len() > MAX_AGENTS {
        return Err(format!("more than {MAX_AGENTS} agents"));
    }
    for (index, agent) in agents.iter().enumerate() {
        if agent.id.trim().is_empty() || agent.command.is_empty() {
            return Err(format!("agent {} needs an id and a command", index + 1));
        }
        if agents[..index].iter().any(|other| other.id == agent.id) {
            return Err(format!("duplicate agent id {}", bounded(&agent.id, 40)));
        }
    }
    Ok(agents)
}

pub(in super::super) fn summary_view(summary: &PlanSummary) -> SummaryView {
    let skip = summary.messages.len().saturating_sub(MAX_MESSAGES);
    SummaryView {
        total: summary.total_tasks,
        pending: summary.pending,
        running: summary.running,
        succeeded: summary.succeeded,
        failed: summary.failed,
        blocked: summary.blocked,
        messages: summary.messages[skip..]
            .iter()
            .map(|m| MessageRow {
                task: bounded(&m.task_id, 40),
                source: bounded(&m.source_agent, 40),
                target: bounded(&m.target_agent, 40),
                summary: bounded(&m.summary, MESSAGE_CHARS),
            })
            .collect(),
    }
}

/// The plan named by the pointer file. A pointer is a bare file name inside the store.
pub(in super::super) fn current_plan(store: &Store) -> Option<PathBuf> {
    let bytes = read_small(&store.pointer()).ok()??;
    let name = String::from_utf8(bytes).ok()?;
    let name = name.trim();
    let safe = !name.is_empty()
        && Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && Path::new(name).components().count() == 1;
    safe.then(|| store.dir.join(name))
        .filter(|path| path.is_file())
}

#[derive(Debug, PartialEq)]
pub(in super::super) struct Loaded {
    pub(super) status: Option<StatusView>,
    pub(super) unavailable: Option<String>,
    pub(super) agents: Vec<AgentEntry>,
    pub(super) agents_note: Option<String>,
    pub(super) cwd_hint: Option<String>,
    pub(super) current: Option<(PathBuf, Result<SummaryView, String>)>,
}

pub(in super::super) fn load(store: &Store) -> Loaded {
    let (status, unavailable) = match read_config(store) {
        Ok(config) => (Some(status_view(config.as_ref())), None),
        Err(reason) => (None, Some(reason)),
    };
    let (agents, agents_note) = match read_agents(store) {
        Ok(agents) if agents.is_empty() => (Vec::new(), Some(String::new())),
        Ok(agents) => (agents, None),
        Err(reason) => (Vec::new(), Some(reason)),
    };
    Loaded {
        status,
        unavailable,
        agents: agents
            .into_iter()
            .map(|agent| AgentEntry {
                id: agent.id,
                capabilities: agent.capabilities,
                command: agent.command,
                selected: false,
            })
            .collect(),
        agents_note,
        cwd_hint: std::env::current_dir()
            .ok()
            .map(|path| path.display().to_string()),
        current: current_plan(store).map(|path| {
            let summary = inspect_plan_state(&path)
                .map(|summary| summary_view(&summary))
                .map_err(|error| describe(&error));
            (path, summary)
        }),
    }
}

/// Only model and effort change; mode and adapter command stay as the operator set them.
pub(in super::super) fn save_choice(
    store: &Store,
    model: &str,
    effort: &str,
) -> Result<StatusView, String> {
    let mut config = read_config(store)?.unwrap_or_default();
    config.controller_model = model.to_owned();
    config.controller_effort = effort.to_owned();
    decision::validate(&config).map_err(|error| describe(&error))?;
    std::fs::create_dir_all(&store.dir)
        .map_err(|error| bounded(&error.to_string(), ERROR_CHARS))?;
    let bytes = serde_json::to_vec_pretty(&config)
        .map_err(|error| bounded(&error.to_string(), ERROR_CHARS))?;
    let temporary = store.config().with_extension("json.tmp");
    std::fs::write(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, store.config()))
        .map_err(|error| bounded(&error.to_string(), ERROR_CHARS))?;
    Ok(status_view(Some(&config)))
}
