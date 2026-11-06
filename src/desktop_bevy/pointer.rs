//! Mouse buttons and wheel over a pane's terminal area.
use super::panes::TerminalArea;
use super::state::Controller;
use super::terminal;
use super::theme::CELL_H as CELL_H_LINES;
use bevy::input::ButtonState;
use bevy::input::mouse::{MouseButtonInput, MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;

fn hovered<'a>(
    areas: impl Iterator<
        Item = (
            &'a TerminalArea,
            &'a RelativeCursorPosition,
            &'a ComputedNode,
        ),
    >,
) -> Option<(TerminalArea, i32, i32)> {
    areas.into_iter().find_map(|(area, rel, node)| {
        if !rel.cursor_over {
            return None;
        }
        let n = rel.normalized?;
        let size = node.size() * node.inverse_scale_factor();
        let (row, col) = terminal::cell_at(
            (n.x + 0.5) * size.x,
            (n.y + 0.5) * size.y,
            area.rows,
            area.cols,
        );
        Some((*area, row, col))
    })
}

pub fn buttons(
    mut events: MessageReader<MouseButtonInput>,
    areas: Query<(&TerminalArea, &RelativeCursorPosition, &ComputedNode)>,
    ctrl: Res<Controller>,
) {
    for ev in events.read() {
        let Some((area, row, col)) = hovered(areas.iter()) else {
            continue;
        };
        let button = match ev.button {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            _ => "middle",
        };
        let kind = if ev.state == ButtonState::Pressed {
            "press"
        } else {
            "release"
        };
        ctrl.get().pointer(area.pane_id, row, col, button, kind);
    }
}

pub fn wheel(
    mut events: MessageReader<MouseWheel>,
    areas: Query<(&TerminalArea, &RelativeCursorPosition, &ComputedNode)>,
    ctrl: Res<Controller>,
) {
    for ev in events.read() {
        let Some((area, _, _)) = hovered(areas.iter()) else {
            continue;
        };
        let lines = match ev.unit {
            MouseScrollUnit::Line => ev.y * 3.0,
            MouseScrollUnit::Pixel => ev.y / CELL_H_LINES,
        }
        .round() as i32;
        if lines != 0 {
            ctrl.get().scroll(area.pane_id, lines);
        }
    }
}
