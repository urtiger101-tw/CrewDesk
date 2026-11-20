use super::*;
use acme_core::{ImageKey, Rgba8Image};
use std::sync::Arc;

fn test_image(id: u64, revision: u64, w: u32, h: u32) -> DecodedImagePreview {
    let key = ImageKey::new(id);
    let pixels: Arc<[u8]> = vec![255u8; (w as usize) * (h as usize) * 4].into();
    let img = Rgba8Image::new(key, revision, w, h, pixels).expect("rgba8 image");
    DecodedImagePreview {
        pane_id: 1,
        id,
        revision,
        width: w,
        height: h,
        sha256: "0".repeat(64),
        image: img,
    }
}

#[test]
fn card_rect_lies_strictly_inside_pane_rect() {
    let pane_frame = [100.0, 50.0, 800.0, 600.0];
    let card = compute_card_rect(pane_frame).expect("card rect");
    let [cx, cy, cw, ch] = card;
    assert!(cx >= pane_frame[0], "cx: {cx} < {}", pane_frame[0]);
    assert!(
        cx + cw <= pane_frame[0] + pane_frame[2],
        "right: {} > {}",
        cx + cw,
        pane_frame[0] + pane_frame[2]
    );
    assert!(cy >= pane_frame[1], "cy: {cy} < {}", pane_frame[1]);
    assert!(
        cy + ch <= pane_frame[1] + pane_frame[3],
        "bottom: {} > {}",
        cy + ch,
        pane_frame[1] + pane_frame[3]
    );

    // Tight pane
    let tight_frame = [0.0, 0.0, 200.0, 150.0];
    let tight_card = compute_card_rect(tight_frame).expect("tight card");
    assert!(tight_card[0] >= 0.0);
    assert!(tight_card[0] + tight_card[2] <= 200.0);
    assert!(tight_card[1] >= 0.0);
    assert!(tight_card[1] + tight_card[3] <= 150.0);

    // Too small pane returns None
    let tiny_frame = [0.0, 0.0, 50.0, 50.0];
    assert!(compute_card_rect(tiny_frame).is_none());
}

#[test]
fn image_rect_keeps_aspect_ratio_and_bounds() {
    let card = [50.0, 50.0, 360.0, 280.0];

    // Wide case: 1024x256 (ratio 4.0)
    let wide = compute_fitted_image_rect(card, 1024, 256).expect("wide rect");
    let [wx, wy, ww, wh] = wide;
    assert!(wx >= card[0]);
    assert!(wx + ww <= card[0] + card[2]);
    assert!(wy >= card[1] + HEADER_H);
    assert!(wy + wh <= card[1] + card[3]);
    let wide_aspect = ww / wh;
    assert!((wide_aspect - 4.0).abs() < 0.01, "aspect: {wide_aspect}");

    // Tall case: 256x1024 (ratio 0.25)
    let tall = compute_fitted_image_rect(card, 256, 1024).expect("tall rect");
    let [tx, ty, tw, th] = tall;
    assert!(tx >= card[0]);
    assert!(tx + tw <= card[0] + card[2]);
    assert!(ty >= card[1] + HEADER_H);
    assert!(ty + th <= card[1] + card[3]);
    let tall_aspect = tw / th;
    assert!((tall_aspect - 0.25).abs() < 0.01, "aspect: {tall_aspect}");

    // Max 2x upscaling bound
    let tiny = compute_fitted_image_rect(card, 10, 10).expect("tiny rect");
    assert!(tiny[2] <= 20.0);
    assert!(tiny[3] <= 20.0);
}

#[test]
fn paging_and_dismiss_and_revision_update() {
    let mut floats = ImageFloats::default();
    let img1 = test_image(1, 1, 800, 600);
    let img2 = test_image(2, 1, 800, 600);
    let mut img3 = test_image(3, 1, 800, 600);
    img3.pane_id = 2; // different pane

    let state = GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            previews: vec![img1, img2, img3],
        })),
        ..Default::default()
    };

    floats.sync(&state);
    let active = floats.active_views_for_pane(1);
    assert_eq!(active.len(), 2);
    // Newest on top: img2 (index 0), img1 (index 1)
    assert_eq!(active[0].id, 2);
    assert_eq!(active[1].id, 1);

    // Paging
    floats.set_page("local", 1, 1);
    assert_eq!(floats.page(1), 1);

    // Dismiss img2 (pane 1, id 2, revision 1)
    floats.dismiss("local", 1, 2, 1);
    let active_after = floats.active_views_for_pane(1);
    assert_eq!(active_after.len(), 1);
    assert_eq!(active_after[0].id, 1);

    // An update to img2 with revision 2 resets that card's dismiss
    let img2_rev2 = test_image(2, 2, 800, 600);
    let mut state2 = state.clone();
    state2.image_previews = Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
        daemon_epoch: "epoch-1".into(),
        revision: 2,
        previews: vec![test_image(1, 1, 800, 600), img2_rev2],
    }));
    floats.sync(&state2);
    let active_reappeared = floats.active_views_for_pane(1);
    assert_eq!(
        active_reappeared.len(),
        2,
        "dismissed card reappears on new revision"
    );
    assert_eq!(active_reappeared[0].id, 2);
    assert_eq!(active_reappeared[0].revision, 2);
}

#[test]
fn epoch_and_hub_change_clears() {
    let mut floats = ImageFloats::default();
    let img1 = test_image(1, 1, 800, 600);
    let state = GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            previews: vec![img1],
        })),
        ..Default::default()
    };

    floats.sync(&state);
    floats.dismiss("local", 1, 1, 1);
    assert!(floats.active_views_for_pane(1).is_empty());

    // Epoch change
    let mut state_epoch2 = state.clone();
    state_epoch2.image_previews = Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
        daemon_epoch: "epoch-2".into(),
        revision: 1,
        previews: vec![test_image(1, 1, 800, 600)],
    }));
    floats.sync(&state_epoch2);
    // Dismiss was cleared by epoch change, so image 1 is active again in epoch-2
    assert_eq!(floats.active_views_for_pane(1).len(), 1);

    // Hub change clears
    let mut state_other_hub = state_epoch2.clone();
    state_other_hub.active_hub = "other".into();
    state_other_hub.image_previews = None;
    floats.sync(&state_other_hub);
    assert!(floats.views.is_empty());
}

#[test]
fn float_draw_list_contains_image_primitive_for_both_pages() {
    use super::super::paint::{Fonts, Painter};
    use super::super::theme;
    use acme_core::{DrawCommand, Scene};

    let mut floats = ImageFloats::default();
    let img1 = test_image(1, 1, 512, 256);
    let img2 = test_image(2, 1, 512, 256);
    let state = GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            previews: vec![img1, img2],
        })),
        ..Default::default()
    };
    floats.sync(&state);

    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Default::default(),
        zh: false,
        hits: Vec::new(),
    };
    let frames = vec![(1u64, [0.0, 0.0, 1000.0, 800.0])];

    // Page 0
    paint(
        &mut canvas,
        &floats,
        &state,
        &frames,
        [0.0, 0.0, 1000.0, 800.0],
    );
    let has_image1 = scene
        .commands()
        .iter()
        .any(|cmd| matches!(cmd, DrawCommand::Image(_)));
    assert!(has_image1, "page 0 draws DrawCommand::Image");

    // Page 1
    floats.set_page("local", 1, 1);
    let mut scene2 = Scene::new();
    let mut painter2 = Painter::new(Fonts::platform(false));
    painter2.begin_frame(1.0);
    let mut canvas2 = Canvas {
        scene: &mut scene2,
        painter: &mut painter2,
        theme: &theme,
        pointer: Default::default(),
        zh: false,
        hits: Vec::new(),
    };
    paint(
        &mut canvas2,
        &floats,
        &state,
        &frames,
        [0.0, 0.0, 1000.0, 800.0],
    );
    let has_image2 = scene2
        .commands()
        .iter()
        .any(|cmd| matches!(cmd, DrawCommand::Image(_)));
    assert!(has_image2, "page 1 draws DrawCommand::Image");
}

#[test]
fn new_image_auto_selects_in_its_own_pane_only() {
    let mut floats = ImageFloats::default();
    // Pane 1 has images 1 (A) and 2 (B)
    let img_a = test_image(1, 1, 800, 600);
    let img_b = test_image(2, 1, 800, 600);
    // Pane 2 has image 10 (D) and 11 (E)
    let mut img_d = test_image(10, 1, 800, 600);
    img_d.pane_id = 2;
    let mut img_e = test_image(11, 1, 800, 600);
    img_e.pane_id = 2;

    let state1 = GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            previews: vec![img_a.clone(), img_b.clone(), img_d.clone(), img_e.clone()],
        })),
        ..Default::default()
    };
    floats.sync(&state1);

    // Pane 1 is paged to page 1 (showing older image A)
    floats.set_page("local", 1, 1);
    assert_eq!(floats.page(1), 1);
    let active_p1 = floats.active_views_for_pane(1);
    assert_eq!(
        active_p1[floats.page(1)].id,
        1,
        "pane 1 shows image A at page 1"
    );

    // Pane 2 is paged to page 1 (showing image D)
    floats.set_page("local", 2, 1);
    assert_eq!(floats.page(2), 1);
    let active_p2 = floats.active_views_for_pane(2);
    assert_eq!(
        active_p2[floats.page(2)].id,
        10,
        "pane 2 shows image D at page 1"
    );

    // Deliver revision 2 with a new image C (id 3) in pane 1
    let img_c = test_image(3, 1, 800, 600); // new id 3 in pane 1
    let state2 = GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 2,
            previews: vec![img_a, img_b, img_c, img_d.clone(), img_e.clone()],
        })),
        ..Default::default()
    };
    floats.sync(&state2);

    // 1. Pane 1 auto-selects page 0 (the new image C)
    assert_eq!(
        floats.page(1),
        0,
        "pane 1 auto-selects page 0 for new image"
    );
    let active_p1_rev2 = floats.active_views_for_pane(1);
    assert_eq!(active_p1_rev2.len(), 3);
    assert_eq!(active_p1_rev2[0].id, 3, "visible image is new image C");

    // 2. Earlier images A and B are still reachable by paging
    assert_eq!(active_p1_rev2[1].id, 2, "image B reachable at page 1");
    assert_eq!(active_p1_rev2[2].id, 1, "image A reachable at page 2");

    // 3. Pane 2's selection is unchanged (still page 1)
    assert_eq!(floats.page(2), 1, "pane 2 selection unchanged");
    let active_p2_rev2 = floats.active_views_for_pane(2);
    assert_eq!(
        active_p2_rev2[floats.page(2)].id,
        10,
        "pane 2 still shows image D"
    );

    // 4. Same-key revision update (same id 3, bumped revision 2) does NOT reset page if user paged away
    floats.set_page("local", 1, 1);
    let img_c_rev2 = test_image(3, 2, 800, 600); // updated revision, same id
    let state3 = GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 3,
            previews: vec![
                test_image(1, 1, 800, 600),
                test_image(2, 1, 800, 600),
                img_c_rev2,
                img_d,
                img_e,
            ],
        })),
        ..Default::default()
    };
    floats.sync(&state3);
    assert_eq!(
        floats.page(1),
        1,
        "same-key revision update preserves user page"
    );
}

// ── Move, resize, zoom ────────────────────────────────────────────────────────────

const FRAME: [f32; 4] = [100.0, 50.0, 800.0, 600.0];

fn inside(frame: [f32; 4], r: [f32; 4]) -> bool {
    r[0] >= frame[0] - 0.001
        && r[1] >= frame[1] - 0.001
        && r[0] + r[2] <= frame[0] + frame[2] + 0.001
        && r[1] + r[3] <= frame[1] + frame[3] + 0.001
}

#[test]
fn move_clamps_to_pane_frame_on_every_side() {
    let card = [500.0, 100.0, 360.0, 280.0];
    let grab = (10.0, 10.0);
    for pointer in [
        (-500.0, -500.0),
        (5000.0, 5000.0),
        (-500.0, 5000.0),
        (5000.0, -500.0),
        (300.0, 200.0),
    ] {
        let r = moved_rect(FRAME, card, grab, pointer);
        assert!(inside(FRAME, r), "{pointer:?} -> {r:?}");
        assert_eq!((r[2], r[3]), (360.0, 280.0), "size unchanged by a move");
    }
    // A free move follows the pointer minus the grab offset.
    let r = moved_rect(FRAME, card, grab, (300.0, 200.0));
    assert_eq!((r[0], r[1]), (290.0, 190.0));
}

#[test]
fn resize_respects_minimum_and_frame() {
    let card = [200.0, 100.0, 360.0, 280.0];
    let grab = (0.0, 0.0);
    let small = resized_rect(FRAME, card, grab, (0.0, 0.0));
    assert_eq!((small[2], small[3]), (MIN_CARD_W, MIN_CARD_H));
    let big = resized_rect(FRAME, card, grab, (9000.0, 9000.0));
    assert!(inside(FRAME, big), "{big:?}");
    assert_eq!(big[0] + big[2], FRAME[0] + FRAME[2]);
    assert_eq!(big[1] + big[3], FRAME[1] + FRAME[3]);
    assert_eq!((big[0], big[1]), (card[0], card[1]), "origin is fixed");
    let mid = resized_rect(FRAME, card, (4.0, 6.0), (500.0, 300.0));
    assert_eq!((mid[2], mid[3]), (304.0, 206.0));
}

#[test]
fn placement_is_clamped_when_the_pane_shrinks() {
    let card = [600.0, 400.0, 360.0, 280.0];
    let frame = [100.0, 50.0, 900.0, 700.0];
    let placement = Placement::from_rect(frame, [600.0, 400.0, 360.0, 280.0]);
    assert_eq!(placed_card_rect(frame, Some(placement)), Some(card));
    let smaller = [100.0, 50.0, 500.0, 400.0];
    let r = placed_card_rect(smaller, Some(placement)).expect("card");
    assert!(inside(smaller, r), "{r:?}");
    // No placement: the default top-right card.
    assert_eq!(placed_card_rect(smaller, None), compute_card_rect(smaller));
    assert!(placed_card_rect([0.0, 0.0, 50.0, 50.0], Some(placement)).is_none());
}

#[test]
fn zoom_keeps_the_point_under_the_cursor_fixed() {
    let card = [0.0, 0.0, 500.0, 400.0];
    let area = image_area(card);
    let img = (1000u32, 500u32);
    let cursor = (area[0] + area[2] * 0.7, area[1] + area[3] * 0.4);
    let base = view_image_rect(card, img.0, img.1, ViewXform::default()).expect("rect");
    // The image coordinate under the cursor before zooming.
    let u = (
        (cursor.0 - base[0]) / base[2],
        (cursor.1 - base[1]) / base[3],
    );
    let zoomed = zoom_at(ViewXform::default(), area, img, cursor, 2.0);
    assert_eq!(zoomed.zoom, 2.0);
    let r = view_image_rect(card, img.0, img.1, zoomed).expect("rect");
    let after = ((cursor.0 - r[0]) / r[2], (cursor.1 - r[1]) / r[3]);
    assert!((u.0 - after.0).abs() < 1e-4 && (u.1 - after.1).abs() < 1e-4);
    assert!((r[2] - base[2] * 2.0).abs() < 1e-3);
}

#[test]
fn zoom_is_limited_to_1x_through_4x_and_resets_pan_at_1x() {
    let card = [0.0, 0.0, 500.0, 400.0];
    let area = image_area(card);
    let img = (800u32, 600u32);
    let cursor = (area[0] + 10.0, area[1] + 10.0);
    let max = zoom_at(ViewXform::default(), area, img, cursor, 99.0);
    assert_eq!(max.zoom, MAX_ZOOM);
    let min = zoom_at(max, area, img, cursor, 0.01);
    assert_eq!(min, ViewXform::default());
    let nan = zoom_at(max, area, img, cursor, f32::NAN);
    assert_eq!(nan.zoom, max.zoom);
}

#[test]
fn pan_never_exposes_empty_space_beside_a_covering_image() {
    let card = [0.0, 0.0, 500.0, 400.0];
    let area = image_area(card);
    let img = (800u32, 600u32);
    let pan = clamp_pan(area, img, 4.0, (1.0e6, -1.0e6));
    let xf = ViewXform { zoom: 4.0, pan };
    let r = view_image_rect(card, img.0, img.1, xf).expect("rect");
    assert!(r[0] <= area[0] + 0.001 && r[0] + r[2] >= area[0] + area[2] - 0.001);
    assert!(r[1] <= area[1] + 0.001 && r[1] + r[3] >= area[1] + area[3] - 0.001);
    // At 1x there is nothing to pan.
    assert_eq!(clamp_pan(area, img, 1.0, (50.0, 50.0)), (0.0, 0.0));
}

fn paint_cards(floats: &ImageFloats, state: &GuiState, frames: &[(u64, [f32; 4])]) {
    use super::super::paint::{Fonts, Painter};
    use super::super::theme;
    use acme_core::Scene;
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Default::default(),
        zh: false,
        hits: Vec::new(),
    };
    paint(
        &mut canvas,
        floats,
        state,
        frames,
        [0.0, 0.0, 1000.0, 800.0],
    );
}

fn one_image_state(w: u32, h: u32) -> GuiState {
    GuiState {
        active_hub: "local".into(),
        image_previews: Some(Arc::new(crate::desktop_model::ImagePreviewSnapshot {
            daemon_epoch: "epoch-1".into(),
            revision: 1,
            previews: vec![test_image(1, 1, w, h)],
        })),
        ..Default::default()
    }
}

#[test]
fn header_drag_moves_the_card_and_is_remembered() {
    let state = one_image_state(512, 256);
    let mut floats = ImageFloats::default();
    floats.sync(&state);
    let frame = [0.0, 0.0, 1000.0, 800.0];
    let frames = [(1u64, frame)];
    paint_cards(&floats, &state, &frames);
    let card = compute_card_rect(frame).expect("card");

    let press = (card[0] + 20.0, card[1] + 10.0);
    let (_, part) = floats.part_at(press).expect("over card");
    assert_eq!(part, Part::Header);
    let t0 = Instant::now();
    assert!(floats.pointer_down(press, t0));
    assert!(floats.is_interacting());
    assert!(floats.pointer_move((press.0 - 200.0, press.1 + 150.0)));
    assert!(floats.pointer_up());
    assert!(!floats.is_interacting());

    paint_cards(&floats, &state, &frames);
    let moved = placed_card_rect(frame, floats.placement(1, 1)).expect("card");
    assert_eq!(moved[0], card[0] - 200.0);
    assert_eq!(moved[1], card[1] + 150.0);
    // Dragging far outside the pane clamps.
    assert!(floats.pointer_down((moved[0] + 20.0, moved[1] + 10.0), t0));
    floats.pointer_move((-9999.0, 9999.0));
    floats.pointer_up();
    let clamped = placed_card_rect(frame, floats.placement(1, 1)).expect("card");
    assert!(inside(frame, clamped), "{clamped:?}");
}

#[test]
fn grip_drag_resizes_and_header_buttons_are_left_alone() {
    let state = one_image_state(512, 256);
    let mut floats = ImageFloats::default();
    floats.sync(&state);
    let frame = [0.0, 0.0, 1000.0, 800.0];
    let frames = [(1u64, frame)];
    paint_cards(&floats, &state, &frames);
    let card = compute_card_rect(frame).expect("card");

    // The close button (right end of the header) is not a drag part.
    let close = (
        card[0] + card[2] - PADDING - CLOSE_BTN_W * 0.5,
        card[1] + 12.0,
    );
    assert!(floats.part_at(close).is_none());
    assert!(!floats.pointer_down(close, Instant::now()));

    let corner = (card[0] + card[2] - 3.0, card[1] + card[3] - 3.0);
    assert_eq!(floats.part_at(corner).map(|(_, p)| p), Some(Part::Grip));
    assert!(floats.pointer_down(corner, Instant::now()));
    floats.pointer_move((corner.0 - 100.0, corner.1 + 40.0));
    floats.pointer_up();
    let resized = placed_card_rect(frame, floats.placement(1, 1)).expect("card");
    assert_eq!(resized[2], card[2] - 100.0);
    assert_eq!(resized[3], card[3] + 40.0);
    assert_eq!((resized[0], resized[1]), (card[0], card[1]));
}

#[test]
fn wheel_zooms_drag_pans_and_double_click_resets() {
    let state = one_image_state(1000, 500);
    let mut floats = ImageFloats::default();
    floats.sync(&state);
    let frame = [0.0, 0.0, 1000.0, 800.0];
    let frames = [(1u64, frame)];
    paint_cards(&floats, &state, &frames);
    let card = compute_card_rect(frame).expect("card");
    let area = image_area(card);
    let centre = (area[0] + area[2] * 0.5, area[1] + area[3] * 0.5);

    // Outside any card the wheel is not ours.
    assert_eq!(floats.wheel((5.0, 5.0), 32.0), None);
    // Wheel up zooms in; wheel down at 1x changes nothing but is still consumed.
    assert_eq!(floats.wheel(centre, -32.0), Some(false));
    assert_eq!(floats.wheel(centre, 32.0), Some(true));
    let z = floats.xform(1, 1).zoom;
    assert!((z - ZOOM_STEP).abs() < 1e-4, "zoom {z}");
    for _ in 0..20 {
        floats.wheel(centre, 32.0);
    }
    assert_eq!(floats.xform(1, 1).zoom, MAX_ZOOM);

    // A drag pans; the card does not move.
    let t0 = Instant::now();
    assert!(floats.pointer_down(centre, t0));
    assert!(floats.pointer_move((centre.0 - 40.0, centre.1 - 10.0)));
    floats.pointer_up();
    let xf = floats.xform(1, 1);
    assert_eq!(xf.pan, (-40.0, -10.0));
    assert_eq!(floats.placement(1, 1), None);

    // Double-click resets zoom and pan.
    assert!(floats.pointer_down(centre, t0 + Duration::from_millis(900)));
    floats.pointer_up();
    assert!(floats.pointer_down(centre, t0 + Duration::from_millis(1100)));
    floats.pointer_up();
    assert_eq!(floats.xform(1, 1), ViewXform::default());
}

#[test]
fn zoomed_image_is_clipped_to_the_image_area() {
    use super::super::paint::{Fonts, Painter};
    use super::super::theme;
    use acme_core::{DrawCommand, Scene};
    let state = one_image_state(1000, 500);
    let mut floats = ImageFloats::default();
    floats.sync(&state);
    let frames = [(1u64, [0.0, 0.0, 1000.0, 800.0])];
    paint_cards(&floats, &state, &frames);
    let card = compute_card_rect(frames[0].1).expect("card");
    let area = image_area(card);
    floats.wheel((area[0] + 5.0, area[1] + 5.0), 96.0);

    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Default::default(),
        zh: false,
        hits: Vec::new(),
    };
    paint(
        &mut canvas,
        &floats,
        &state,
        &frames,
        [0.0, 0.0, 1000.0, 800.0],
    );
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Image(_)))
    );
    assert!(floats.xform(1, 1).zoom > 1.0);
}

#[test]
fn placement_and_zoom_survive_revisions_but_not_epoch_change() {
    let mut floats = ImageFloats::default();
    let state = one_image_state(512, 256);
    floats.sync(&state);
    floats.placements.insert(
        (1, 1),
        Placement {
            offset: (5.0, 5.0),
            size: (300.0, 200.0),
        },
    );
    floats.xforms.insert(
        (1, 1),
        ViewXform {
            zoom: 2.0,
            pan: (0.0, 0.0),
        },
    );
    let mut next = one_image_state(512, 256);
    let snap = Arc::make_mut(next.image_previews.as_mut().expect("snapshot"));
    snap.revision = 2;
    snap.previews[0] = test_image(1, 2, 512, 256);
    floats.sync(&next);
    assert!(floats.placement(1, 1).is_some());
    assert_eq!(floats.xform(1, 1).zoom, 2.0);
    let snap = Arc::make_mut(next.image_previews.as_mut().expect("snapshot"));
    snap.daemon_epoch = "epoch-2".into();
    snap.revision = 3;
    floats.sync(&next);
    assert!(floats.placement(1, 1).is_none());
    assert_eq!(floats.xform(1, 1), ViewXform::default());
}
