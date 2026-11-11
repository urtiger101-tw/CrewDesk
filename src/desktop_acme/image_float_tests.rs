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
