//! Read-only floating cards for Sigma generated image previews painted over pane pN.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, UiAction};
use super::paint::{self, TextSpec};
use crate::desktop_model::{DecodedImagePreview, GuiState};
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_CARD_W: f32 = 360.0;
pub const DEFAULT_CARD_H: f32 = 280.0;
pub const HEADER_H: f32 = 26.0;
pub const INSET: f32 = 8.0;
pub const TOP: f32 = 34.0;
pub const PADDING: f32 = 6.0;
pub const NAV_BTN_W: f32 = 20.0;
pub const CLOSE_BTN_W: f32 = 22.0;

#[derive(Debug, Default)]
pub struct ImageFloats {
    views: Vec<DecodedImagePreview>,
    hub: String,
    epoch: String,
    revision: u64,
    dismissed: HashSet<(u64, u64, u64)>, // (pane_id, id, revision)
    pages: BTreeMap<u64, usize>,         // pane_id -> page_index
}

impl ImageFloats {
    pub fn sync(&mut self, state: &GuiState) {
        if state.active_hub != self.hub {
            self.hub = state.active_hub.clone();
            self.views.clear();
            self.dismissed.clear();
            self.pages.clear();
        }
        let Some(snapshot) = state.image_previews.as_deref() else {
            self.views.clear();
            return;
        };
        if snapshot.daemon_epoch != self.epoch {
            self.epoch = snapshot.daemon_epoch.clone();
            self.views.clear();
            self.dismissed.clear();
            self.pages.clear();
        }
        if snapshot.revision != self.revision || self.views.is_empty() {
            self.revision = snapshot.revision;
            let old_views = std::mem::replace(&mut self.views, snapshot.previews.clone());

            // When a new image id appears for a pane, auto-select it (page 0, newest first).
            // Do not reset other panes or change page for same-key updates.
            if !old_views.is_empty() {
                let mut panes_with_new_id = HashSet::new();
                for view in &self.views {
                    let is_new_id = !old_views
                        .iter()
                        .any(|old| old.pane_id == view.pane_id && old.id == view.id);
                    if is_new_id {
                        panes_with_new_id.insert(view.pane_id);
                    }
                }
                for pane in panes_with_new_id {
                    self.pages.insert(pane, 0);
                }
            }

            // Retain dismissed only if an exact (pane, id, rev) matches; a new revision of
            // the same id resets dismiss and displays again.
            self.dismissed.retain(|(p, id, rev)| {
                self.views
                    .iter()
                    .any(|v| v.pane_id == *p && v.id == *id && v.revision == *rev)
            });
        }
    }

    pub fn dismiss(&mut self, _hub: &str, pane: u64, id: u64, revision: u64) {
        self.dismissed.insert((pane, id, revision));
    }

    pub fn set_page(&mut self, _hub: &str, pane: u64, page: usize) {
        self.pages.insert(pane, page);
    }

    pub fn page(&self, pane: u64) -> usize {
        self.pages.get(&pane).copied().unwrap_or(0)
    }

    pub fn active_views_for_pane(&self, pane: u64) -> Vec<&DecodedImagePreview> {
        self.views
            .iter()
            .rev() // newest first
            .filter(|v| {
                v.pane_id == pane && !self.dismissed.contains(&(v.pane_id, v.id, v.revision))
            })
            .collect()
    }
}

pub fn compute_card_rect(frame: [f32; 4]) -> Option<[f32; 4]> {
    let [px, py, pw, ph] = frame;
    let avail_w = (pw - INSET * 2.0).max(0.0);
    let avail_h = (ph - TOP - INSET).max(0.0);
    if avail_w < 120.0 || avail_h < 80.0 {
        return None;
    }
    let card_w = DEFAULT_CARD_W.min(avail_w);
    let card_h = DEFAULT_CARD_H.min(avail_h);
    let card_x = (px + pw - card_w - INSET)
        .max(px + INSET)
        .min(px + pw - card_w);
    let card_y = (py + TOP).min(py + ph - card_h);
    Some([card_x, card_y, card_w, card_h])
}

pub fn compute_fitted_image_rect(card_rect: [f32; 4], img_w: u32, img_h: u32) -> Option<[f32; 4]> {
    let [cx, cy, cw, ch] = card_rect;
    let area_x = cx + PADDING;
    let area_y = cy + HEADER_H + PADDING;
    let area_w = (cw - PADDING * 2.0).max(0.0);
    let area_h = (ch - HEADER_H - PADDING * 2.0).max(0.0);
    if area_w < 1.0 || area_h < 1.0 || img_w == 0 || img_h == 0 {
        return None;
    }
    let scale = (area_w / img_w as f32).min(area_h / img_h as f32).min(2.0);
    let target_w = img_w as f32 * scale;
    let target_h = img_h as f32 * scale;
    let img_x = area_x + (area_w - target_w) * 0.5;
    let img_y = area_y + (area_h - target_h) * 0.5;
    Some([img_x, img_y, target_w, target_h])
}

pub fn paint(
    canvas: &mut Canvas<'_>,
    floats: &ImageFloats,
    _state: &GuiState,
    frames: &[(u64, [f32; 4])],
    _area: [f32; 4],
) {
    for (pane_id, frame) in frames {
        let active_views = floats.active_views_for_pane(*pane_id);
        if active_views.is_empty() {
            continue;
        }
        let Some(card_rect) = compute_card_rect(*frame) else {
            continue;
        };
        let n = active_views.len();
        let page = floats.page(*pane_id).min(n.saturating_sub(1));
        let active = active_views[page];

        // 1. Register card body hit (inert, consumes clicks and pointer wheel)
        canvas.hit(
            card_rect,
            UiAction::ImagePreviewCard {
                pane: *pane_id,
                id: active.id,
            },
        );

        // 2. Draw card background
        let c = &canvas.theme.colors;
        canvas.panel(
            card_rect,
            c.surface_overlay,
            c.border,
            canvas.theme.radii.md,
        );

        // 3. Header
        let [cx, cy, cw, _] = card_rect;
        let label = format!("image {}/{}", page + 1, n);
        let title_w = (cw - CLOSE_BTN_W - NAV_BTN_W * 2.0 - PADDING * 3.0).max(0.0);
        canvas.label(
            [cx + PADDING, cy, title_w, HEADER_H],
            &label,
            TextSpec::ui(SMALL_SIZE).bold(),
            c.foreground,
        );

        // Navigation buttons
        let mut right = cx + cw - PADDING;
        right -= CLOSE_BTN_W;
        canvas.button(
            [right, cy + 2.0, CLOSE_BTN_W, CLOSE_BTN_W],
            "×",
            ButtonKind::Ghost,
            UiAction::DismissImagePreview {
                pane: *pane_id,
                id: active.id,
                revision: active.revision,
            },
        );

        if n > 1 {
            right -= 4.0 + NAV_BTN_W;
            let next_page = if page + 1 < n { page + 1 } else { page };
            canvas.button(
                [right, cy + 2.0, NAV_BTN_W, CLOSE_BTN_W],
                "›",
                ButtonKind::Ghost,
                UiAction::ImagePreviewPage {
                    pane: *pane_id,
                    page: next_page,
                },
            );

            right -= 4.0 + NAV_BTN_W;
            let prev_page = page.saturating_sub(1);
            canvas.button(
                [right, cy + 2.0, NAV_BTN_W, CLOSE_BTN_W],
                "‹",
                ButtonKind::Ghost,
                UiAction::ImagePreviewPage {
                    pane: *pane_id,
                    page: prev_page,
                },
            );
        }

        // 4. Draw image
        if let Some(img_rect) = compute_fitted_image_rect(card_rect, active.width, active.height) {
            paint::push_clip(canvas.scene, card_rect);
            paint::image(canvas.scene, img_rect, active.image.clone());
            paint::pop_clip(canvas.scene);
        }
    }
}

#[cfg(test)]
#[path = "image_float_tests.rs"]
mod tests;
