//! Floating cards for generated image previews painted over pane pN. A card can be moved
//! (header drag) and resized (bottom-right grip); the wheel zooms the image around the cursor,
//! a drag pans it while zoomed, and a double-click resets the zoom.
use super::canvas::{self, ButtonKind, Canvas, SMALL_SIZE, UiAction};
use super::paint::{self, TextSpec};
use crate::desktop_model::{DecodedImagePreview, GuiState};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

pub const DEFAULT_CARD_W: f32 = 360.0;
pub const DEFAULT_CARD_H: f32 = 280.0;
pub const HEADER_H: f32 = 26.0;
pub const INSET: f32 = 8.0;
pub const TOP: f32 = 34.0;
pub const PADDING: f32 = 6.0;
pub const NAV_BTN_W: f32 = 20.0;
pub const CLOSE_BTN_W: f32 = 22.0;
/// Smallest card a resize may produce.
pub const MIN_CARD_W: f32 = 200.0;
pub const MIN_CARD_H: f32 = 140.0;
/// Side of the square resize grip in the card's bottom-right corner.
pub const GRIP: f32 = 16.0;
pub const MIN_ZOOM: f32 = 1.0;
pub const MAX_ZOOM: f32 = 4.0;
/// Zoom multiplier for one 32 px wheel notch.
pub const ZOOM_STEP: f32 = 1.25;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const DOUBLE_CLICK_SLOP: f32 = 6.0;

type Point = (f32, f32);
type CardKey = (u64, u64); // (pane_id, image id)

/// Where a card sits inside its pane, remembered per (pane, image id). The offset is relative
/// to the pane's top-left so the card follows the pane when it moves or resizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub offset: Point,
    pub size: Point,
}

impl Placement {
    pub fn from_rect(frame: [f32; 4], rect: [f32; 4]) -> Self {
        Self {
            offset: (rect[0] - frame[0], rect[1] - frame[1]),
            size: (rect[2], rect[3]),
        }
    }
}

/// Zoom (1x..=4x of the fitted size) and pan (screen offset of the image centre from the
/// centre of the image area) of one image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewXform {
    pub zoom: f32,
    pub pan: Point,
}

impl Default for ViewXform {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: (0.0, 0.0),
        }
    }
}

/// Which part of a card a point is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Header area that is not a button: drags the card.
    Header,
    /// Bottom-right corner: resizes the card.
    Grip,
    /// The image area: wheel zoom, drag pan, double-click reset.
    Image,
}

/// Geometry of one painted card, kept for pointer hit testing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardGeom {
    pub pane: u64,
    pub id: u64,
    pub frame: [f32; 4],
    pub card: [f32; 4],
    pub header: [f32; 4],
    pub grip: [f32; 4],
    pub area: [f32; 4],
    pub image: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Interaction {
    Move { key: CardKey, grab: Point },
    Resize { key: CardKey, grab: Point },
    Pan { key: CardKey, last: Point },
}

/// Cursor shape a point calls for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    Grab,
    Grabbing,
    Resize,
    Pan,
}

#[derive(Debug, Default)]
pub struct ImageFloats {
    views: Vec<DecodedImagePreview>,
    hub: String,
    epoch: String,
    revision: u64,
    dismissed: HashSet<(u64, u64, u64)>, // (pane_id, id, revision)
    pages: BTreeMap<u64, usize>,         // pane_id -> page_index
    placements: BTreeMap<CardKey, Placement>,
    xforms: BTreeMap<CardKey, ViewXform>,
    geoms: RefCell<Vec<CardGeom>>,
    interaction: Option<Interaction>,
    last_click: Option<(Instant, Point)>,
}

impl ImageFloats {
    pub fn sync(&mut self, state: &GuiState) {
        if state.active_hub != self.hub {
            self.hub = state.active_hub.clone();
            self.views.clear();
            self.dismissed.clear();
            self.pages.clear();
            self.placements.clear();
            self.xforms.clear();
            self.interaction = None;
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
            self.placements.clear();
            self.xforms.clear();
            self.interaction = None;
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

            // Forget placement and zoom of images the daemon no longer holds.
            let views = &self.views;
            let live = |k: &CardKey| views.iter().any(|v| v.pane_id == k.0 && v.id == k.1);
            self.placements.retain(|k, _| live(k));
            self.xforms.retain(|k, _| live(k));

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

    /// Title for the card header: the file name stored with the image, if the GUI learnt it.
    pub fn title(&self, view: &DecodedImagePreview) -> Option<String> {
        crate::image_preview::title_of(view.pane_id, view.id)
    }

    pub fn placement(&self, pane: u64, id: u64) -> Option<Placement> {
        self.placements.get(&(pane, id)).copied()
    }

    pub fn xform(&self, pane: u64, id: u64) -> ViewXform {
        self.xforms.get(&(pane, id)).copied().unwrap_or_default()
    }

    /// True while a drag (move, resize or pan) is in progress.
    pub fn is_interacting(&self) -> bool {
        self.interaction.is_some()
    }

    fn geom(&self, key: CardKey) -> Option<CardGeom> {
        self.geoms
            .borrow()
            .iter()
            .find(|g| (g.pane, g.id) == key)
            .copied()
    }

    /// The topmost painted card under `point` and the part of it that is hit. Close and page
    /// buttons are not parts: they stay with the normal hit list.
    pub fn part_at(&self, point: Point) -> Option<(CardGeom, Part)> {
        let geoms = self.geoms.borrow();
        let g = geoms
            .iter()
            .rev()
            .find(|g| canvas::contains(g.card, point))?;
        let part = if canvas::contains(g.grip, point) {
            Some(Part::Grip)
        } else if canvas::contains(g.header, point) {
            Some(Part::Header)
        } else if canvas::contains(g.area, point) {
            Some(Part::Image)
        } else {
            None
        };
        part.map(|p| (*g, p))
    }

    /// True when `point` is over any painted card (the wheel never reaches the pane there).
    pub fn over_card(&self, point: Point) -> bool {
        self.geoms
            .borrow()
            .iter()
            .any(|g| canvas::contains(g.card, point))
    }

    /// Start an interaction for a left press. False when the press is not for the card (a
    /// button, or outside every card) and must go through the normal hit list.
    pub fn pointer_down(&mut self, point: Point, now: Instant) -> bool {
        let Some((g, part)) = self.part_at(point) else {
            return false;
        };
        let key = (g.pane, g.id);
        match part {
            Part::Header => {
                self.interaction = Some(Interaction::Move {
                    key,
                    grab: (point.0 - g.card[0], point.1 - g.card[1]),
                });
            }
            Part::Grip => {
                self.interaction = Some(Interaction::Resize {
                    key,
                    grab: (
                        g.card[0] + g.card[2] - point.0,
                        g.card[1] + g.card[3] - point.1,
                    ),
                });
            }
            Part::Image => {
                let double = self.last_click.is_some_and(|(at, p)| {
                    now.duration_since(at) <= DOUBLE_CLICK
                        && (p.0 - point.0).abs() <= DOUBLE_CLICK_SLOP
                        && (p.1 - point.1).abs() <= DOUBLE_CLICK_SLOP
                });
                if double {
                    self.last_click = None;
                    self.xforms.remove(&key);
                } else {
                    self.last_click = Some((now, point));
                    if self.xform(key.0, key.1).zoom > MIN_ZOOM {
                        self.interaction = Some(Interaction::Pan { key, last: point });
                    }
                }
            }
        }
        true
    }

    /// Apply a pointer move to the active interaction. True when something changed.
    pub fn pointer_move(&mut self, point: Point) -> bool {
        let Some(interaction) = self.interaction else {
            return false;
        };
        let key = match interaction {
            Interaction::Move { key, .. }
            | Interaction::Resize { key, .. }
            | Interaction::Pan { key, .. } => key,
        };
        let Some(g) = self.geom(key) else {
            self.interaction = None;
            return false;
        };
        match interaction {
            Interaction::Move { grab, .. } => {
                let rect = moved_rect(g.frame, g.card, grab, point);
                self.placements
                    .insert(key, Placement::from_rect(g.frame, rect));
            }
            Interaction::Resize { grab, .. } => {
                let rect = resized_rect(g.frame, g.card, grab, point);
                self.placements
                    .insert(key, Placement::from_rect(g.frame, rect));
            }
            Interaction::Pan { last, .. } => {
                let xf = self.xform(key.0, key.1);
                let pan = (xf.pan.0 + point.0 - last.0, xf.pan.1 + point.1 - last.1);
                let next = ViewXform {
                    zoom: xf.zoom,
                    pan: clamp_pan(g.area, g.image, xf.zoom, pan),
                };
                self.xforms.insert(key, next);
                self.interaction = Some(Interaction::Pan { key, last: point });
            }
        }
        true
    }

    /// End the active interaction. True when one was active.
    pub fn pointer_up(&mut self) -> bool {
        self.interaction.take().is_some()
    }

    /// Wheel over a card: zoom around the cursor when over the image. `None` when the point is
    /// not over a card; `Some(changed)` otherwise (the wheel is consumed either way).
    pub fn wheel(&mut self, point: Point, delta_y: f32) -> Option<bool> {
        let (g, part) = match self.part_at(point) {
            Some(hit) => hit,
            None => return self.over_card(point).then_some(false),
        };
        if part != Part::Image || !delta_y.is_finite() || delta_y == 0.0 {
            return Some(false);
        }
        let key = (g.pane, g.id);
        let xf = self.xform(key.0, key.1);
        let target = xf.zoom * ZOOM_STEP.powf(delta_y / 32.0);
        let next = zoom_at(xf, g.area, g.image, point, target);
        if next == xf {
            return Some(false);
        }
        if next == ViewXform::default() {
            self.xforms.remove(&key);
        } else {
            self.xforms.insert(key, next);
        }
        Some(true)
    }

    /// Cursor for a hover position (or the active drag).
    pub fn cursor_at(&self, point: Point) -> Option<CursorKind> {
        match self.interaction {
            Some(Interaction::Move { .. } | Interaction::Pan { .. }) => {
                return Some(CursorKind::Grabbing);
            }
            Some(Interaction::Resize { .. }) => return Some(CursorKind::Resize),
            None => {}
        }
        let (g, part) = self.part_at(point)?;
        match part {
            Part::Header => Some(CursorKind::Grab),
            Part::Grip => Some(CursorKind::Resize),
            Part::Image if self.xform(g.pane, g.id).zoom > MIN_ZOOM => Some(CursorKind::Pan),
            Part::Image => None,
        }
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

/// Keep `rect` inside `frame`: its size is capped at the frame's, its origin pulled inside.
pub fn clamp_rect_to_frame(frame: [f32; 4], rect: [f32; 4]) -> [f32; 4] {
    let w = rect[2].min(frame[2]).max(0.0);
    let h = rect[3].min(frame[3]).max(0.0);
    let x = rect[0].clamp(frame[0], (frame[0] + frame[2] - w).max(frame[0]));
    let y = rect[1].clamp(frame[1], (frame[1] + frame[3] - h).max(frame[1]));
    [x, y, w, h]
}

/// The card for a pane frame: the default top-right spot, or the remembered placement clamped
/// into the frame. `None` when the pane is too small to hold a card.
pub fn placed_card_rect(frame: [f32; 4], placement: Option<Placement>) -> Option<[f32; 4]> {
    let default = compute_card_rect(frame)?;
    let Some(p) = placement else {
        return Some(default);
    };
    let min_w = MIN_CARD_W.min(frame[2]);
    let min_h = MIN_CARD_H.min(frame[3]);
    let rect = [
        frame[0] + p.offset.0,
        frame[1] + p.offset.1,
        p.size.0.max(min_w),
        p.size.1.max(min_h),
    ];
    Some(clamp_rect_to_frame(frame, rect))
}

/// New card rect while dragging the header: the grab offset is kept, the card stays in `frame`.
pub fn moved_rect(frame: [f32; 4], card: [f32; 4], grab: Point, pointer: Point) -> [f32; 4] {
    clamp_rect_to_frame(
        frame,
        [pointer.0 - grab.0, pointer.1 - grab.1, card[2], card[3]],
    )
}

/// New card rect while dragging the grip: the top-left stays, the bottom-right follows the
/// pointer (minus the grab offset), within the minimum size and the frame.
pub fn resized_rect(frame: [f32; 4], card: [f32; 4], grab: Point, pointer: Point) -> [f32; 4] {
    let max_w = (frame[0] + frame[2] - card[0]).max(0.0);
    let max_h = (frame[1] + frame[3] - card[1]).max(0.0);
    let w = (pointer.0 + grab.0 - card[0])
        .max(MIN_CARD_W.min(max_w))
        .min(max_w);
    let h = (pointer.1 + grab.1 - card[1])
        .max(MIN_CARD_H.min(max_h))
        .min(max_h);
    [card[0], card[1], w, h]
}

/// The area of a card that shows the image.
pub fn image_area(card_rect: [f32; 4]) -> [f32; 4] {
    let [cx, cy, cw, ch] = card_rect;
    [
        cx + PADDING,
        cy + HEADER_H + PADDING,
        (cw - PADDING * 2.0).max(0.0),
        (ch - HEADER_H - PADDING * 2.0).max(0.0),
    ]
}

/// Scale that fits the image into the area (never above 2x for small images).
pub fn fit_scale(area: [f32; 4], image: (u32, u32)) -> f32 {
    if image.0 == 0 || image.1 == 0 {
        return 0.0;
    }
    (area[2] / image.0 as f32)
        .min(area[3] / image.1 as f32)
        .min(2.0)
}

/// Pan limited so the zoomed image always covers the area along any axis it overflows.
pub fn clamp_pan(area: [f32; 4], image: (u32, u32), zoom: f32, pan: Point) -> Point {
    let scale = fit_scale(area, image) * zoom;
    let max_x = ((image.0 as f32 * scale - area[2]) / 2.0).max(0.0);
    let max_y = ((image.1 as f32 * scale - area[3]) / 2.0).max(0.0);
    (pan.0.clamp(-max_x, max_x), pan.1.clamp(-max_y, max_y))
}

/// Zoom to `target` (clamped to 1x..=4x) keeping the image point under `cursor` fixed.
pub fn zoom_at(
    xf: ViewXform,
    area: [f32; 4],
    image: (u32, u32),
    cursor: Point,
    target: f32,
) -> ViewXform {
    let zoom = if target.is_finite() {
        target.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        xf.zoom
    };
    let ratio = zoom / xf.zoom;
    let c = (
        cursor.0 - (area[0] + area[2] * 0.5),
        cursor.1 - (area[1] + area[3] * 0.5),
    );
    let pan = (
        c.0 - (c.0 - xf.pan.0) * ratio,
        c.1 - (c.1 - xf.pan.1) * ratio,
    );
    ViewXform {
        zoom,
        pan: clamp_pan(area, image, zoom, pan),
    }
}

/// Where the image is drawn for a zoom and pan (`ViewXform::default()` is the fitted rect).
pub fn view_image_rect(
    card_rect: [f32; 4],
    img_w: u32,
    img_h: u32,
    xf: ViewXform,
) -> Option<[f32; 4]> {
    let area = image_area(card_rect);
    if area[2] < 1.0 || area[3] < 1.0 || img_w == 0 || img_h == 0 {
        return None;
    }
    let scale = fit_scale(area, (img_w, img_h)) * xf.zoom;
    let pan = clamp_pan(area, (img_w, img_h), xf.zoom, xf.pan);
    let target_w = img_w as f32 * scale;
    let target_h = img_h as f32 * scale;
    let img_x = area[0] + (area[2] - target_w) * 0.5 + pan.0;
    let img_y = area[1] + (area[3] - target_h) * 0.5 + pan.1;
    Some([img_x, img_y, target_w, target_h])
}

#[cfg(test)]
pub fn compute_fitted_image_rect(card_rect: [f32; 4], img_w: u32, img_h: u32) -> Option<[f32; 4]> {
    view_image_rect(card_rect, img_w, img_h, ViewXform::default())
}

pub fn paint(
    canvas: &mut Canvas<'_>,
    floats: &ImageFloats,
    _state: &GuiState,
    frames: &[(u64, [f32; 4])],
    _area: [f32; 4],
) {
    let mut geoms = Vec::new();
    for (pane_id, frame) in frames {
        let active_views = floats.active_views_for_pane(*pane_id);
        if active_views.is_empty() {
            continue;
        }
        let n = active_views.len();
        let page = floats.page(*pane_id).min(n.saturating_sub(1));
        let active = active_views[page];
        let Some(card_rect) = placed_card_rect(*frame, floats.placement(*pane_id, active.id))
        else {
            continue;
        };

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

        // 3. Header: title on the left, buttons on the right.
        let [cx, cy, cw, ch] = card_rect;
        let mut buttons_w = PADDING + CLOSE_BTN_W;
        if n > 1 {
            buttons_w += (4.0 + NAV_BTN_W) * 2.0;
        }
        let title_w = (cw - buttons_w - PADDING).max(0.0);
        let name = floats.title(active);
        let label = match (name, n) {
            (Some(name), 1) => name,
            (Some(name), n) => format!("{name} ({}/{n})", page + 1),
            (None, _) => format!("image {}/{}", page + 1, n),
        };
        canvas.label(
            [cx + PADDING, cy, title_w, HEADER_H],
            &label,
            TextSpec::ui(SMALL_SIZE).bold(),
            c.foreground,
        );
        let header = [cx, cy, title_w + PADDING, HEADER_H];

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

        // 4. Draw image (clipped to the image area so a zoomed image stays below the header)
        let area = image_area(card_rect);
        let xf = floats.xform(*pane_id, active.id);
        if let Some(img_rect) = view_image_rect(card_rect, active.width, active.height, xf) {
            paint::push_clip(canvas.scene, area);
            paint::image(canvas.scene, img_rect, active.image.clone());
            paint::pop_clip(canvas.scene);
        }

        // 5. Resize grip: three small stepped marks in the bottom-right corner.
        let grip = [cx + cw - GRIP, cy + ch - GRIP, GRIP, GRIP];
        let c = &canvas.theme.colors;
        for step in 0..3 {
            let off = 4.0 + step as f32 * 4.0;
            canvas.fill(
                [grip[0] + GRIP - off - 2.0, grip[1] + GRIP - 4.0, 2.0, 2.0],
                c.muted_foreground,
                0.0,
            );
            if step > 0 {
                canvas.fill(
                    [grip[0] + GRIP - 4.0, grip[1] + GRIP - off - 2.0, 2.0, 2.0],
                    c.muted_foreground,
                    0.0,
                );
            }
        }

        geoms.push(CardGeom {
            pane: *pane_id,
            id: active.id,
            frame: *frame,
            card: card_rect,
            header,
            grip,
            area,
            image: (active.width, active.height),
        });
    }
    *floats.geoms.borrow_mut() = geoms;
}

#[cfg(test)]
#[path = "image_float_tests.rs"]
mod tests;
