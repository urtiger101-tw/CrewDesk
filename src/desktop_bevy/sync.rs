//! Backend wake-ups and viewport sizing.
use super::chrome::Workspace;
use super::state::{Controller, ViewDirty, Wake};
use super::theme::{CELL_H, CELL_W, PANE_HEADER};
use bevy::prelude::*;

/// Pull a new `GuiState` when the backend signalled one (or on the reactive tick).
pub fn poll(ctrl: Res<Controller>, wake: Res<Wake>, mut dirty: ResMut<ViewDirty>) {
    wake.take();
    if ctrl.get().poll() {
        dirty.0 = true;
    }
}

/// Grid size that fits a workspace of `size` logical pixels. One header row and the
/// card margins are reserved per pane row, so the daemon never overflows the card.
pub fn grid_size(size: Vec2) -> (i32, i32) {
    let cols = ((size.x - 18.0) / CELL_W).floor() as i32;
    let rows = ((size.y - PANE_HEADER - 12.0) / CELL_H).floor() as i32;
    (cols, rows)
}

pub fn viewport(
    ctrl: Res<Controller>,
    area: Query<&ComputedNode, (With<Workspace>, Changed<ComputedNode>)>,
) {
    for node in &area {
        let size = node.size() * node.inverse_scale_factor();
        if size.x > 0.0 && size.y > 0.0 {
            let (cols, rows) = grid_size(size);
            ctrl.get().viewport(cols, rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_pixels_become_cells() {
        let (cols, rows) = grid_size(Vec2::new(
            18.0 + CELL_W * 100.0,
            PANE_HEADER + 12.0 + CELL_H * 30.0,
        ));
        assert_eq!((cols, rows), (100, 30));
    }
}
