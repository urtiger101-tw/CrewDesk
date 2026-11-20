//! Icon rail shown when the sidebar is collapsed.

use super::super::canvas::{ButtonKind, Canvas, SMALL_SIZE, UI_SIZE, UiAction};
use super::super::chrome::{
    CONTROL_H, ROW_GAP, SECTION_GAP, SIDEBAR_PAD, TOOLTIP_GAP, TOOLTIP_H, TOOLTIP_PAD, fits,
};
use super::super::model::{AgentModel, ChromeModel, SidebarMode};
use super::super::paint::{self, Face, TextSpec};
use super::super::theme::{agent_color, state_color};
use super::agents::{agent_glyph, ordered_agents, state_text};
use crate::desktop_protocol::PaneState;

/// Rail icon button edge: the rail's inner width (`RAIL_W - 2 * SIDEBAR_PAD`).
pub(super) const RAIL_BTN: f32 = CONTROL_H;
/// State dot on an agent icon.
const RAIL_DOT: f32 = 7.0;

/// What the rail draws in its agent column: the first `shown` agents, then (when `more > 0`)
/// a `+more` chip in the last slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RailFit {
    pub shown: usize,
    pub more: usize,
}

/// Slots of `RAIL_BTN` + `ROW_GAP` that fit in `height`, shared between agents and the chip.
/// The chip only appears when it owns a slot, so `more > 0` implies something is drawn.
pub(super) fn rail_fit(height: f32, agents: usize) -> RailFit {
    let slots = if height >= RAIL_BTN {
        ((height + ROW_GAP) / (RAIL_BTN + ROW_GAP)).floor() as usize
    } else {
        0
    };
    if agents <= slots {
        RailFit {
            shown: agents,
            more: 0,
        }
    } else if slots == 0 {
        RailFit { shown: 0, more: 0 }
    } else {
        let shown = slots - 1;
        RailFit {
            shown,
            more: agents - shown,
        }
    }
}

/// Indices (ascending) of the `shown` agents the rail draws. Overflow keeps the sidebar order
/// except that the focused agent, then Blocked agents, take the visible slots first.
pub(super) fn rail_visible(agents: &[&AgentModel], shown: usize) -> Vec<usize> {
    let mut ranked: Vec<usize> = (0..agents.len()).collect();
    ranked.sort_by_key(|&i| {
        if agents[i].focused {
            0
        } else if agents[i].state == PaneState::Blocked {
            1
        } else {
            2
        }
    });
    ranked.truncate(shown);
    ranked.sort_unstable();
    ranked
}

/// Icon rail: `»` on top, one icon per agent (sidebar order) and Settings at the bottom.
/// A button is skipped unless it lies wholly inside the rail, like the expanded sidebar.
/// Hover labels are drawn by `rail_tooltip` after the panes so they stay on top.
pub fn rail(canvas: &mut Canvas<'_>, rect: [f32; 4], model: &ChromeModel) {
    let c = canvas.theme.colors;
    canvas.panel(rect, c.surface, c.border, canvas.theme.radii.md);
    paint::push_clip(canvas.scene, rect);
    let x = rect[0] + (rect[2] - RAIL_BTN) / 2.0;
    let top = rect[1] + SIDEBAR_PAD;
    let bottom = (rect[1] + rect[3] - SIDEBAR_PAD).max(top);
    let expand = [x, top, RAIL_BTN, RAIL_BTN];
    if fits(expand, rect) {
        canvas.button(
            expand,
            "»",
            ButtonKind::Icon,
            UiAction::SetSidebar(SidebarMode::Expanded),
        );
    }
    let settings = [x, bottom - RAIL_BTN, RAIL_BTN, RAIL_BTN];
    let settings_shown = fits(settings, rect) && settings[1] >= expand[1] + RAIL_BTN + ROW_GAP;
    if settings_shown {
        canvas.button(settings, "⚙", ButtonKind::Icon, UiAction::OpenSettings);
    }
    let list_top = expand[1] + RAIL_BTN + SECTION_GAP;
    let list_bottom = if settings_shown {
        settings[1] - SECTION_GAP
    } else {
        bottom
    };
    let agents = ordered_agents(model);
    let fit = rail_fit(list_bottom - list_top, agents.len());
    let visible = rail_visible(&agents, fit.shown);
    let mut y = list_top;
    for &i in &visible {
        let r = [x, y, RAIL_BTN, RAIL_BTN];
        if fits(r, rect) {
            rail_agent(canvas, r, agents[i]);
        }
        y += RAIL_BTN + ROW_GAP;
    }
    let chip = [x, y, RAIL_BTN, RAIL_BTN];
    if fit.more > 0 && fits(chip, rect) {
        let text = format!("+{}", fit.more);
        let action = UiAction::SetSidebar(SidebarMode::Expanded);
        let hidden_blocked = (0..agents.len())
            .filter(|i| !visible.contains(i))
            .any(|i| agents[i].state == PaneState::Blocked);
        if hidden_blocked {
            let fill = if canvas.hovered(chip) {
                c.ghost_hover
            } else {
                c.warning.with_alpha(0.16)
            };
            canvas.panel(chip, fill, c.warning.with_alpha(0.6), canvas.theme.radii.md);
            canvas.label_centered(chip, &text, TextSpec::ui(UI_SIZE), c.warning);
            canvas.hit(chip, action);
        } else {
            canvas.button(chip, &text, ButtonKind::Ghost, action);
        }
    }
    paint::pop_clip(canvas.scene);
}

pub(super) fn rail_agent(canvas: &mut Canvas<'_>, r: [f32; 4], agent: &AgentModel) {
    let c = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    let fill = if canvas.hovered(r) {
        c.ghost_hover
    } else if agent.focused {
        c.secondary
    } else {
        c.muted
    };
    let edge = if agent.focused {
        c.ring.with_alpha(0.6)
    } else if agent.state == PaneState::Blocked {
        c.warning.with_alpha(0.6)
    } else {
        c.border
    };
    canvas.panel(r, fill, edge, radius);
    canvas.hit(
        r,
        UiAction::FocusAgent {
            tab_id: agent.tab_id,
            pane_id: agent.pane_id,
        },
    );
    let identity = agent_color(canvas.theme, agent.agent.as_deref());
    canvas.label_centered(
        r,
        &agent_glyph(agent),
        TextSpec {
            face: Face::Symbol,
            ..TextSpec::ui(UI_SIZE)
        },
        identity,
    );
    let ring = RAIL_DOT + 2.0;
    let dot = [
        r[0] + r[2] - ring + 1.0,
        r[1] + r[3] - ring + 1.0,
        RAIL_DOT,
        RAIL_DOT,
    ];
    canvas.fill(
        [dot[0] - 1.0, dot[1] - 1.0, ring, ring],
        c.surface,
        ring / 2.0,
    );
    canvas.fill(dot, state_color(canvas.theme, agent.state), RAIL_DOT / 2.0);
}

/// Hover label for a rail control; `None` when the action has none.
pub(super) fn rail_tooltip_text(
    zh: bool,
    action: &UiAction,
    model: &ChromeModel,
) -> Option<String> {
    let t = |en: &'static str, zh_text: &'static str| if zh { zh_text } else { en };
    match action {
        UiAction::FocusAgent { pane_id, .. } => {
            let agent = model.agents.iter().find(|a| a.pane_id == *pane_id)?;
            let name = agent.agent.as_deref().unwrap_or(t("Terminal", "終端機"));
            let mut text = format!("{name} · {}", state_text(zh, agent));
            let glyph = agent_glyph(agent);
            let shared = model
                .agents
                .iter()
                .any(|a| a.pane_id != agent.pane_id && agent_glyph(a) == glyph);
            if shared {
                let detail = if agent.title.is_empty() {
                    &agent.project
                } else {
                    &agent.title
                };
                if !detail.is_empty() {
                    text.push_str(" · ");
                    text.push_str(detail);
                }
            }
            Some(text)
        }
        UiAction::OpenSettings => Some(t("Settings", "設定").to_owned()),
        UiAction::SetSidebar(SidebarMode::Expanded) => Some(format!(
            "{}  Ctrl+Shift+B",
            t("Expand sidebar", "展開側邊欄")
        )),
        _ => None,
    }
}

/// Tooltip of the `+N` chip.
pub(super) fn rail_more_tooltip_text(zh: bool, more: usize) -> String {
    if zh {
        format!("另外 {more} 個代理")
    } else {
        format!("{more} more agents")
    }
}

/// Tooltip to the right of the rail control under the pointer, drawn above the panes.
/// `hits` is the range of `canvas.hits` the rail registered.
pub fn rail_tooltip(
    canvas: &mut Canvas<'_>,
    window: [f32; 4],
    hits: std::ops::Range<usize>,
    model: &ChromeModel,
) {
    let Some(pos) = canvas.pointer.pos else {
        return;
    };
    if model.dialog != super::super::model::Dialog::None || model.menu.is_some() {
        return;
    }
    let Some(hit) = super::super::canvas::hit_at(&canvas.hits[hits.clone()], pos) else {
        return;
    };
    let (anchor, action) = (hit.rect, hit.action.clone());
    // The `+N` chip shares the expand action; it is the second such hit the rail registers.
    let rail_hits = &canvas.hits[hits];
    let is_chip = action == UiAction::SetSidebar(SidebarMode::Expanded)
        && rail_hits
            .iter()
            .filter(|h| h.action == action)
            .position(|h| h.rect == anchor)
            .is_some_and(|i| i > 0);
    let text = if is_chip {
        let drawn = rail_hits
            .iter()
            .filter(|h| matches!(h.action, UiAction::FocusAgent { .. }))
            .count();
        rail_more_tooltip_text(canvas.zh, model.agents.len().saturating_sub(drawn))
    } else if let Some(text) = rail_tooltip_text(canvas.zh, &action, model) {
        text
    } else {
        return;
    };
    let spec = TextSpec::ui(SMALL_SIZE);
    let w = canvas.painter.measure(&text, spec).width + 2.0 * TOOLTIP_PAD;
    let max_x = (window[0] + window[2] - w).max(window[0]);
    let x = (anchor[0] + anchor[2] + SIDEBAR_PAD + TOOLTIP_GAP).min(max_x);
    let max_y = (window[1] + window[3] - TOOLTIP_H).max(window[1]);
    let y = (anchor[1] + (anchor[3] - TOOLTIP_H) / 2.0).clamp(window[1], max_y);
    let rect = [x, y, w, TOOLTIP_H];
    let c = canvas.theme.colors;
    canvas.panel(rect, c.surface_overlay, c.border, canvas.theme.radii.sm);
    canvas.label_centered(rect, &text, spec, c.foreground);
}
