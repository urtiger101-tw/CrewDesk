//! Terminal grid rendering: one absolutely placed text node per coalesced run (not per
//! cell), a background rect only where a run has one, plus the cursor and IME preedit.
use super::theme::{self, CELL_H, CELL_W};
use super::widgets;
use crate::desktop_view::grid::Run;
use crate::desktop_view::panes::PaneView;
use bevy::prelude::*;
use bevy::text::LineHeight;

/// Pixel rectangle of a run inside the terminal area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
}

pub fn rect(row: u16, col: u16, cols: u16) -> CellRect {
    CellRect {
        left: f32::from(col) * CELL_W,
        top: f32::from(row) * CELL_H,
        width: f32::from(cols) * CELL_W,
    }
}

/// Grid cell under a point given in pixels from the terminal's top-left corner.
pub fn cell_at(x: f32, y: f32, rows: u16, cols: u16) -> (i32, i32) {
    let clamp = |v: f32, max: u16| (v.floor() as i32).clamp(0, i32::from(max.saturating_sub(1)));
    (clamp(y / CELL_H, rows), clamp(x / CELL_W, cols))
}

fn placed(r: CellRect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(r.left),
        top: Val::Px(r.top),
        width: Val::Px(r.width),
        height: Val::Px(CELL_H),
        overflow: Overflow::clip(),
        ..default()
    }
}

fn run_bundle(run: &Run) -> impl Bundle {
    let mut font = widgets::mono_font();
    if run.bold {
        font.weight = bevy::text::FontWeight::BOLD;
    }
    (
        placed(rect(run.row, run.col, run.cols)),
        Text::new(run.text.clone()),
        font,
        LineHeight::Px(CELL_H),
        TextColor(theme::rgb(run.fg)),
        BackgroundColor(run.bg.map_or(Color::NONE, theme::rgb)),
        TextLayout::no_wrap(),
    )
}

/// Spawn the cells of one pane under `parent` (the clipped terminal area).
pub fn spawn(parent: &mut ChildSpawnerCommands, pane: &PaneView, preedit: &str) {
    for run in &pane.runs {
        let mut e = parent.spawn(run_bundle(run));
        if run.underline {
            e.with_child((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    right: Val::Px(0.0),
                    bottom: Val::Px(2.0),
                    height: Val::Px(1.0),
                    ..default()
                },
                BackgroundColor(theme::rgb(run.fg)),
            ));
        }
    }
    if !pane.cursor_visible || !pane.focused {
        return;
    }
    let cursor = rect(pane.cursor_row, pane.cursor_col, 1);
    if preedit.is_empty() {
        parent.spawn((
            BackgroundColor(theme::hex(0x6cc4ff, 0xb0)),
            Node {
                border_radius: BorderRadius::all(Val::Px(2.0)),
                ..placed(cursor)
            },
        ));
    } else {
        let width = unicode_width::UnicodeWidthStr::width(preedit).max(1) as u16;
        let r = rect(pane.cursor_row, pane.cursor_col, width);
        parent.spawn((
            Node {
                border: UiRect::bottom(Val::Px(1.0)),
                ..placed(r)
            },
            Text::new(preedit),
            widgets::mono_font(),
            LineHeight::Px(CELL_H),
            TextColor(theme::ACCENT),
            BorderColor::all(theme::ACCENT),
            BackgroundColor(theme::hex(0x0d131d, 0xf0)),
            TextLayout::no_wrap(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_land_on_the_cell_grid_and_points_map_back() {
        let r = rect(2, 10, 3);
        assert_eq!((r.left, r.top, r.width), (84.0, 36.0, 3.0 * CELL_W));
        assert_eq!(cell_at(r.left + 1.0, r.top + 1.0, 20, 60), (2, 10));
        assert_eq!(cell_at(-5.0, 1e6, 20, 60), (19, 0));
    }
}
