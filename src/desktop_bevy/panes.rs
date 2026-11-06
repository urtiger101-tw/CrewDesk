//! Pane frames: glass card per visible pane, placed by the daemon layout rectangle,
//! with a header (state dot, title, autofocus badge) over the clipped terminal area.
use super::actions::Action;
use super::terminal;
use super::theme::{self, PANE_HEADER};
use super::widgets;
use crate::desktop_view::panes::PaneView;
use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;

/// Terminal area of one pane; pointer and wheel input resolve against it.
#[derive(Component, Clone, Copy, Debug)]
pub struct TerminalArea {
    pub pane_id: u64,
    pub rows: u16,
    pub cols: u16,
}

/// Percent rectangle of a pane in a viewport of `vcols` x `vrows` cells.
pub fn percent_rect(p: &PaneView, vcols: u16, vrows: u16) -> [f32; 4] {
    let (vc, vr) = (f32::from(vcols.max(1)), f32::from(vrows.max(1)));
    [
        f32::from(p.col) / vc * 100.0,
        f32::from(p.row) / vr * 100.0,
        f32::from(p.cols) / vc * 100.0,
        f32::from(p.rows) / vr * 100.0,
    ]
}

fn header(card: &mut ChildSpawnerCommands, pane: &PaneView, zh: bool) {
    card.spawn(Node {
        height: Val::Px(PANE_HEADER),
        padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
        align_items: AlignItems::Center,
        column_gap: Val::Px(8.0),
        ..default()
    })
    .with_children(|h| {
        h.spawn(widgets::dot(theme::state_color(pane.state)));
        h.spawn(widgets::label(pane.title.clone(), 12.0, theme::TEXT));
        h.spawn(widgets::label(pane.state, 11.0, theme::TEXT_MUTED));
        if pane.autofocus {
            h.spawn(widgets::chip()).with_children(|c| {
                c.spawn(widgets::label(
                    if zh { "自動聚焦" } else { "autofocus" },
                    10.0,
                    theme::ACCENT,
                ));
            });
        }
    });
}

pub fn spawn(
    parent: &mut ChildSpawnerCommands,
    pane: &PaneView,
    viewport: (u16, u16),
    preedit: &str,
    zh: bool,
) {
    let [left, top, width, height] = percent_rect(pane, viewport.0, viewport.1);
    let edge = if pane.focused {
        theme::hex(0x6cc4ff, 0x90)
    } else {
        theme::GLASS_EDGE
    };
    parent
        .spawn((Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(left),
            top: Val::Percent(top),
            width: Val::Percent(width),
            height: Val::Percent(height),
            padding: UiRect::all(Val::Px(3.0)),
            ..default()
        },))
        .with_children(|slot| {
            slot.spawn((
                widgets::glass(
                    Node {
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    theme::RADIUS_LG,
                ),
                Button,
                Action::FocusPane(pane.pane_id),
            ))
            .insert(BorderColor::all(edge))
            .with_children(|card| {
                header(card, pane, zh);
                card.spawn((
                    Node {
                        flex_grow: 1.0,
                        margin: UiRect::new(Val::Px(6.0), Val::Px(6.0), Val::Px(0.0), Val::Px(6.0)),
                        border_radius: BorderRadius::all(Val::Px(theme::RADIUS_MD)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(theme::TERMINAL_BG),
                    RelativeCursorPosition::default(),
                    TerminalArea {
                        pane_id: pane.pane_id,
                        rows: pane.rows,
                        cols: pane.cols,
                    },
                ))
                .with_children(|area| {
                    terminal::spawn(area, pane, if pane.focused { preedit } else { "" });
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_view::{panes, sample};

    #[test]
    fn side_by_side_panes_split_the_viewport() {
        let views = panes::panes(&sample::sample_frame());
        assert_eq!(percent_rect(&views[0], 120, 36), [0.0, 0.0, 50.0, 100.0]);
        assert_eq!(percent_rect(&views[1], 120, 36), [50.0, 0.0, 50.0, 100.0]);
    }
}
