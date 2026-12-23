//! Agent list grouped by state, with its rows and the status text.

use super::super::canvas::{Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::super::chrome::{HEADER_H, HEADER_SIZE, ROW_GAP, visible};
use super::super::model::{AgentModel, ChromeModel};
use super::super::paint::{self, Face, TextSpec};
use super::super::theme::{agent_color, state_color};
use super::{AGENT_ROW_H, Column, end_section, section_header};
use crate::desktop_protocol::PaneState;

/// Needs you (Blocked, only when some agent is) / Done / Working / Idle (including
/// Unknown), with an independent clip so a long agent list cannot displace Recent or the
/// bottom controls.
pub(super) fn agent_section(
    canvas: &mut Canvas<'_>,
    col: Column,
    y: f32,
    bottom: f32,
    model: &ChromeModel,
) -> (f32, [f32; 4], f32) {
    if bottom - y < HEADER_H + ROW_GAP {
        return (bottom, [col.x, bottom, col.w, 0.0], 0.0);
    }
    let title = canvas.t(
        "AGENTS · visible · observed here",
        "代理 · 目前窗格 · 本次觀測",
    );
    let top = section_header(canvas, col, y, title);
    let area = [col.x, top, col.w, (bottom - top).max(0.0)];
    let mut y = top - model.agent_scroll.max(0.0);
    let start = y;
    paint::push_clip(canvas.scene, area);
    for state in AGENT_GROUPS {
        let agents = group_agents(model, state);
        if state == PaneState::Blocked && agents.is_empty() {
            continue;
        }
        let group = match state {
            PaneState::Blocked => canvas.t("Needs you", "需要你"),
            PaneState::Done => canvas.t("Done", "完成"),
            PaneState::Working => canvas.t("Working", "進行中"),
            _ => canvas.t("Idle", "閒置"),
        };
        let header = [col.x, y, col.w, HEADER_H];
        if visible(header, area).is_some() {
            canvas.label(
                header,
                &format!("{group}  {}", agents.len()),
                TextSpec::ui(HEADER_SIZE).bold(),
                canvas.theme.colors.muted_foreground,
            );
        }
        y += HEADER_H + ROW_GAP;
        for agent in agents {
            agent_row(canvas, area, [col.x, y, col.w, AGENT_ROW_H], agent);
            y += AGENT_ROW_H + ROW_GAP;
        }
    }
    paint::pop_clip(canvas.scene);
    let content = y - start;
    (end_section(top + content).min(bottom), area, content)
}

/// Agent groups in the order the sidebar (and the rail) lists them.
const AGENT_GROUPS: [PaneState; 4] = [
    PaneState::Blocked,
    PaneState::Done,
    PaneState::Working,
    PaneState::Idle,
];

/// Agents of one group: Idle includes Unknown.
fn group_agents(model: &ChromeModel, group: PaneState) -> Vec<&AgentModel> {
    model
        .agents
        .iter()
        .filter(|a| match group {
            PaneState::Idle => matches!(a.state, PaneState::Idle | PaneState::Unknown),
            _ => a.state == group,
        })
        .collect()
}

/// Every agent row of the expanded sidebar, in its order.
pub(super) fn ordered_agents(model: &ChromeModel) -> Vec<&AgentModel> {
    AGENT_GROUPS
        .into_iter()
        .flat_map(|group| group_agents(model, group))
        .collect()
}

/// Letter of the agent's name (upper-cased), or `◆` for a plain terminal.
pub(super) fn agent_glyph(agent: &AgentModel) -> String {
    agent
        .agent
        .as_deref()
        .and_then(|name| name.chars().next())
        .map_or_else(|| "◆".into(), |letter| letter.to_uppercase().to_string())
}

pub(super) fn agent_row(canvas: &mut Canvas<'_>, clip: [f32; 4], r: [f32; 4], agent: &AgentModel) {
    let Some(vis) = visible(r, clip) else {
        return;
    };
    let c = canvas.theme.colors;
    if canvas.hovered(vis) {
        canvas.fill(r, c.ghost_hover, canvas.theme.radii.sm);
    } else if agent.focused {
        canvas.panel(
            r,
            c.secondary,
            c.ring.with_alpha(0.6),
            canvas.theme.radii.sm,
        );
    }
    canvas.hit(
        vis,
        UiAction::FocusAgent {
            tab_id: agent.tab_id,
            pane_id: agent.pane_id,
        },
    );
    let glyph = agent_glyph(agent);
    let identity = agent_color(canvas.theme, agent.agent.as_deref());
    canvas.fill(
        [r[0], r[1] + 3.0, 20.0, 20.0],
        identity.with_alpha(0.12),
        canvas.theme.radii.sm,
    );
    canvas.label_centered(
        [r[0], r[1] + 3.0, 20.0, 20.0],
        &glyph,
        TextSpec {
            face: Face::Symbol,
            ..TextSpec::ui(UI_SIZE)
        },
        identity,
    );
    let name = agent
        .agent
        .as_deref()
        .unwrap_or(canvas.t("Terminal", "終端機"));
    let title = if agent.project.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {}", agent.project)
    };
    let state = state_text(canvas.zh, agent);
    let state = state.as_str();
    let state_w = canvas
        .painter
        .measure(state, TextSpec::ui(TINY_SIZE + 1.0))
        .width;
    let right = r[0] + r[2] - 4.0;
    canvas.label(
        [right - state_w, r[1] + 3.0, state_w, 18.0],
        state,
        TextSpec::ui(TINY_SIZE + 1.0),
        state_color(canvas.theme, agent.state),
    );
    canvas.label(
        [
            r[0] + 24.0,
            r[1] + 3.0,
            (r[2] - 32.0 - state_w).max(0.0),
            18.0,
        ],
        &title,
        TextSpec::ui(SMALL_SIZE),
        identity,
    );
    let secs = agent.observed_secs;
    let elapsed = if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    };
    let time_w = canvas
        .painter
        .measure(&elapsed, TextSpec::ui(TINY_SIZE + 1.0))
        .width;
    canvas.label(
        [right - time_w, r[1] + 24.0, time_w, 16.0],
        &elapsed,
        TextSpec::ui(TINY_SIZE + 1.0),
        c.muted_foreground,
    );
    canvas.label(
        [
            r[0] + 24.0,
            r[1] + 24.0,
            (r[2] - 32.0 - time_w).max(0.0),
            16.0,
        ],
        &agent.title,
        TextSpec::ui(SMALL_SIZE),
        c.muted_foreground,
    );
}

/// Row status text; a Working parent with running subagents reports their count.
pub(super) fn state_text(zh: bool, agent: &AgentModel) -> String {
    let pick = |en: &'static str, zh_text: &'static str| if zh { zh_text } else { en };
    match agent.state {
        PaneState::Working if agent.subagents_running > 0 => {
            let n = agent.subagents_running;
            if zh {
                format!("● 工作中 · {n} 子代理")
            } else {
                format!("● Working · {n} sub")
            }
        }
        PaneState::Done => pick("✓ Done", "✓ 完成").to_owned(),
        PaneState::Working => pick("● Working", "● 進行中").to_owned(),
        PaneState::Blocked => pick("! Blocked", "! 需要你").to_owned(),
        PaneState::Idle => pick("○ Idle", "○ 閒置").to_owned(),
        PaneState::Unknown => pick("? Unknown", "? 未知").to_owned(),
    }
}
