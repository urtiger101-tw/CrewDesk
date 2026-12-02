use super::*;
use crate::api::ApiError;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

fn hex_key(id: usize) -> String {
    format!("{:064x}", id)
}

fn make_png(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("header");
        let data = color.repeat((w * h) as usize);
        writer.write_image_data(&data).expect("image data");
    }
    out
}

#[test]
fn cli_parse_validations() {
    let dir = std::env::temp_dir();
    let valid_png_path = dir.join("crewdesk_test_image.png");
    let mut f = File::create(&valid_png_path).expect("create test png");
    f.write_all(&make_png(10, 10, [255, 0, 0, 255]))
        .expect("write test png");
    drop(f);

    let not_png_path = dir.join("crewdesk_test_image.txt");
    let mut f2 = File::create(&not_png_path).expect("create test txt");
    f2.write_all(b"hello").expect("write test txt");
    drop(f2);

    // 1. Missing --file
    let err = parse_cli(&["--pane".into(), "p1".into()], Some(1)).unwrap_err();
    assert!(err.contains("--file is required"), "{err}");

    // 2. Relative path
    let err = parse_cli(&["--file".into(), "relative.png".into()], Some(1)).unwrap_err();
    assert!(err.contains("path must be absolute"), "{err}");

    // 3. Non-.png
    let err = parse_cli(
        &["--file".into(), not_png_path.to_string_lossy().into()],
        Some(1),
    )
    .unwrap_err();
    assert!(err.contains("must be a .png"), "{err}");

    // 4. Missing file
    let missing_path = dir.join("non_existent_image_12345.png");
    let err = parse_cli(
        &["--file".into(), missing_path.to_string_lossy().into()],
        Some(1),
    )
    .unwrap_err();
    assert!(err.contains("cannot read file"), "{err}");

    // 5. Missing env
    let err = parse_cli(
        &["--file".into(), valid_png_path.to_string_lossy().into()],
        None,
    )
    .unwrap_err();
    assert!(err.contains("CREWDESK_PANE_ID is not set"), "{err}");

    // 6. --pane != CREWDESK_PANE_ID
    let err = parse_cli(
        &[
            "--pane".into(),
            "p2".into(),
            "--file".into(),
            valid_png_path.to_string_lossy().into(),
        ],
        Some(1),
    )
    .unwrap_err();
    assert!(err.contains("--pane must equal CREWDESK_PANE_ID"), "{err}");

    // 7. Success case
    let spec = parse_cli(
        &[
            "--pane".into(),
            "p1".into(),
            "--file".into(),
            valid_png_path.to_string_lossy().into(),
        ],
        Some(1),
    )
    .expect("valid cli parse");
    assert_eq!(spec.pane, 1);
    assert_eq!(spec.file_path, valid_png_path);

    let _ = std::fs::remove_file(valid_png_path);
    let _ = std::fs::remove_file(not_png_path);
}

#[test]
fn decode_and_reencode_2000x500_aspect_bounds() {
    let dir = std::env::temp_dir();
    let img_path = dir.join("crewdesk_test_2000x500.png");
    let raw = make_png(2000, 500, [100, 150, 200, 255]);
    std::fs::write(&img_path, &raw).expect("write 2000x500");

    let prepared = prepare_preview(&img_path).expect("prepare 2000x500");
    let edge = MAX_PREVIEW_DIMENSION;
    assert!(prepared.width <= edge, "width: {}", prepared.width);
    assert!(prepared.height <= edge, "height: {}", prepared.height);
    assert_eq!(prepared.width, edge);
    assert_eq!(prepared.height, edge / 4);
    // Aspect within 1 pixel: 2000/500 = 4.0 at the longest allowed edge
    let aspect_orig = 2000.0 / 500.0;
    let aspect_scaled = prepared.width as f64 / prepared.height as f64;
    assert!((aspect_orig - aspect_scaled).abs() < 0.01);
    assert!(prepared.png.len() <= MAX_PNG_BYTES);

    let _ = std::fs::remove_file(&img_path);
}

#[test]
fn over_cap_dimensions_and_corrupt_png_rejected() {
    let dir = std::env::temp_dir();

    // Over-cap dimension: header says 8193x10
    let over_cap_path = dir.join("crewdesk_test_overcap.png");
    let over_cap = make_png(8193, 10, [1, 2, 3, 255]);
    std::fs::write(&over_cap_path, &over_cap).expect("write over cap");
    let err = prepare_preview(&over_cap_path).unwrap_err();
    assert!(err.contains("exceed 8192 limit"), "{err}");
    let _ = std::fs::remove_file(over_cap_path);

    // Non-PNG bytes renamed .png
    let corrupt_path = dir.join("crewdesk_corrupt.png");
    std::fs::write(&corrupt_path, b"not a png at all").expect("write corrupt");
    let err = prepare_preview(&corrupt_path).unwrap_err();
    assert!(err.contains("valid PNG signature"), "{err}");
    let _ = std::fs::remove_file(corrupt_path);
}

#[test]
fn store_upsert_eviction_and_cleanup() {
    let mut store = Store::default();
    let png1 = make_png(100, 100, [1, 1, 1, 255]);
    let hash1 = format!("{:x}", Sha256::digest(&png1));

    // 1. Initial insert
    let (id1, rev1) = store
        .upsert(1, hex_key(1), png1.clone(), 100, 100, hash1.clone())
        .expect("upsert 1");
    assert_eq!(id1, 1);
    assert_eq!(rev1, 1);
    assert_eq!(store.revision(), 1);

    // 2. Same key -> same id, revision + 1
    let (id2, rev2) = store
        .upsert(1, hex_key(1), png1.clone(), 100, 100, hash1.clone())
        .expect("upsert same key");
    assert_eq!(id2, id1);
    assert_eq!(rev2, 2);
    assert_eq!(store.revision(), 2);

    // 3. 5th preview in same pane evicts oldest
    let (id_b, _) = store
        .upsert(1, hex_key(2), png1.clone(), 100, 100, hash1.clone())
        .expect("key2");
    let (_id_c, _) = store
        .upsert(1, hex_key(3), png1.clone(), 100, 100, hash1.clone())
        .expect("key3");
    let (_id_d, _) = store
        .upsert(1, hex_key(4), png1.clone(), 100, 100, hash1.clone())
        .expect("key4");
    assert_eq!(store.len(), 4);

    let (id_e, _) = store
        .upsert(1, hex_key(5), png1.clone(), 100, 100, hash1.clone())
        .expect("key5");
    assert_eq!(store.len(), 4, "5th preview must evict oldest");
    // Oldest was id1 ("hex_key(1)"), so id1 is gone
    let snapshot = store.snapshot("epoch", 1 << 20);
    assert!(!snapshot.previews.iter().any(|p| p.id == id1));
    assert!(snapshot.previews.iter().any(|p| p.id == id_b));
    assert!(snapshot.previews.iter().any(|p| p.id == id_e));

    // 4. Pane close drops
    store.pane_removed(1);
    assert_eq!(store.len(), 0);
    assert_eq!(store.snapshot("epoch", 1 << 20).previews.len(), 0);
}

#[test]
fn store_total_bytes_cap() {
    let mut store = Store::default();
    // Use smaller artificial cap or fill with items
    let large_png = vec![0u8; 5 * 1024 * 1024]; // 5 MiB
    let (id1, _) = store
        .upsert(1, hex_key(1), large_png.clone(), 100, 100, "0".repeat(64))
        .expect("5mb 1");
    let (_id2, _) = store
        .upsert(2, hex_key(2), large_png.clone(), 100, 100, "0".repeat(64))
        .expect("5mb 2");
    let (_id3, _) = store
        .upsert(3, hex_key(3), large_png.clone(), 100, 100, "0".repeat(64))
        .expect("5mb 3");
    assert_eq!(store.total_bytes(), 15 * 1024 * 1024);

    // Adding 4th 5 MiB brings total to 20 MiB > 16 MiB, so oldest must be evicted
    let (id4, _) = store
        .upsert(4, hex_key(4), large_png.clone(), 100, 100, "0".repeat(64))
        .expect("5mb 4");
    assert!(store.total_bytes() <= MAX_TOTAL_STORE_BYTES);
    let snapshot = store.snapshot("epoch", 1 << 20);
    assert!(!snapshot.previews.iter().any(|p| p.id == id1));
    assert!(snapshot.previews.iter().any(|p| p.id == id4));
}

#[test]
fn payload_validation_checks_hash_and_header() {
    let valid_png = make_png(100, 100, [1, 2, 3, 255]);
    let valid_hash = format!("{:x}", Sha256::digest(&valid_png));

    assert!(validate_image_payload(&valid_png, 100, 100, &valid_hash).is_ok());

    // Bad sha256 refused
    let err = validate_image_payload(&valid_png, 100, 100, &"0".repeat(64)).unwrap_err();
    assert!(err.message.contains("sha256 mismatch"));

    // Header dimensions mismatch refused
    let err = validate_image_payload(&valid_png, 200, 200, &valid_hash).unwrap_err();
    assert!(err.message.contains("dimensions do not match"));

    // Empty bytes refused
    let err = validate_image_payload(&[], 100, 100, "").unwrap_err();
    assert!(err.message.contains("bounds"));
}

#[test]
fn wire_message_fits_frame_and_capability_withholding() {
    use crewdesk_proto::desktop_protocol::{
        GridLimits, GridServerMessage, GridVersion, GridWelcome, MAX_FRAME_BYTES, fits_frame,
    };
    use crewdesk_proto::image_preview::ImagePreviewView;

    fn mock_welcome(frame_bytes: u32, caps: Vec<String>) -> GridWelcome {
        GridWelcome {
            request_id: 1,
            protocol: "crewdesk-grid".into(),
            version: GridVersion { major: 1, minor: 0 },
            daemon_epoch: "epoch-1".into(),
            client_id: 1,
            enabled_capabilities: caps,
            limits: GridLimits {
                frame_bytes,
                ..Default::default()
            },
            terminal_engine: "vt100".into(),
            terminal_version: "1.0".into(),
            attributes: vec![],
            modes: vec![],
            focus_model: "click".into(),
            resize_policy: "client".into(),
        }
    }

    // Max size preview: 600 KiB
    let max_png = vec![120u8; 600 * 1024];
    let preview = ImagePreviewView {
        pane_id: 1,
        id: 1,
        revision: 1,
        width: 1024,
        height: 768,
        sha256: "0".repeat(64),
        png: max_png,
    };
    let snapshot = Snapshot {
        daemon_epoch: "epoch-1".into(),
        revision: 1,
        previews: vec![preview],
    };
    let message = GridServerMessage::ImagePreviews(snapshot);
    assert!(
        fits_frame(&message, MAX_FRAME_BYTES),
        "max size preview must fit in MAX_FRAME_BYTES"
    );

    // Withholding capability
    let mut welcome_small = mock_welcome(512 * 1024, vec!["full".into(), "image_previews".into()]);
    crate::server::desktop::withhold_unfit_image_previews(&mut welcome_small, true);
    assert!(
        !welcome_small
            .enabled_capabilities
            .iter()
            .any(|c| c == "image_previews"),
        "must be withheld when frame_bytes too small"
    );

    let mut welcome_remote = mock_welcome(
        MAX_FRAME_BYTES,
        vec!["full".into(), "image_previews".into()],
    );
    crate::server::desktop::withhold_unfit_image_previews(&mut welcome_remote, false);
    assert!(
        !welcome_remote
            .enabled_capabilities
            .iter()
            .any(|c| c == "image_previews"),
        "must be withheld when client is non-local"
    );

    let mut welcome_local_ok = mock_welcome(
        MAX_FRAME_BYTES,
        vec!["full".into(), "image_previews".into()],
    );
    crate::server::desktop::withhold_unfit_image_previews(&mut welcome_local_ok, true);
    assert!(
        welcome_local_ok
            .enabled_capabilities
            .iter()
            .any(|c| c == "image_previews"),
        "granted when local and frame_bytes adequate"
    );
}

#[test]
fn store_canonical_hex_key_enforced() {
    let mut store = Store::default();
    let png = make_png(10, 10, [1, 1, 1, 255]);
    let hash = format!("{:x}", Sha256::digest(&png));

    assert!(
        store
            .upsert(1, hex_key(1), png.clone(), 10, 10, hash.clone())
            .is_ok()
    );

    let err_upper = store
        .upsert(1, "A".repeat(64), png.clone(), 10, 10, hash.clone())
        .unwrap_err();
    assert_eq!(err_upper.code, "invalid_argument");

    let err_short = store
        .upsert(1, "a".repeat(63), png.clone(), 10, 10, hash.clone())
        .unwrap_err();
    assert_eq!(err_short.code, "invalid_argument");

    let err_long = store
        .upsert(1, "a".repeat(65), png.clone(), 10, 10, hash.clone())
        .unwrap_err();
    assert_eq!(err_long.code, "invalid_argument");

    let err_nonhex = store
        .upsert(1, "g".repeat(64), png.clone(), 10, 10, hash.clone())
        .unwrap_err();
    assert_eq!(err_nonhex.code, "invalid_argument");
}

#[test]
fn store_max_previews_count_cap() {
    let mut store = Store::default();
    let png = make_png(10, 10, [1, 1, 1, 255]);
    let hash = format!("{:x}", Sha256::digest(&png));

    for i in 1..=65 {
        store
            .upsert(i, hex_key(i), png.clone(), 10, 10, hash.clone())
            .expect("upsert");
    }
    assert_eq!(store.len(), MAX_PREVIEWS);
    assert_eq!(store.len(), 64);
    let snap = store.snapshot("epoch", 1 << 20);
    assert!(
        !snap.previews.iter().any(|p| p.id == 1),
        "oldest preview (id 1) must be evicted"
    );
    assert!(
        snap.previews.iter().any(|p| p.id == 65),
        "newest preview (id 65) must be present"
    );
}

#[test]
fn texture_identity_keyed_by_sha256() {
    let png1 = make_png(10, 10, [255, 0, 0, 255]);
    let hash1 = format!("{:x}", Sha256::digest(&png1));
    let png2 = make_png(10, 10, [0, 255, 0, 255]);
    let hash2 = format!("{:x}", Sha256::digest(&png2));
    assert_ne!(hash1, hash2);

    let img1 =
        crate::desktop_model::decode_preview_to_rgba8(1, 1, 10, 10, &hash1, &png1).expect("img1");
    let img2 =
        crate::desktop_model::decode_preview_to_rgba8(1, 1, 10, 10, &hash2, &png2).expect("img2");
    assert_ne!(
        img1.key(),
        img2.key(),
        "same id and revision with different hash gives a new texture key"
    );
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDBA_0632
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn make_random_png_525k(seed: u64) -> (Vec<u8>, Vec<u8>) {
    let w = 512u32;
    let h = 256u32;
    let mut raw_rgba = vec![0u8; (w * h * 4) as usize];
    let mut s = seed;
    for b in &mut raw_rgba {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
        *b = (s >> 33) as u8;
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().expect("header");
        writer.write_image_data(&raw_rgba).expect("write data");
    }
    let target_len = 525 * 1024;
    if out.len() < target_len {
        let iend = out.split_off(out.len() - 12);
        let needed = target_len - out.len() - 12;
        let chunk_data = vec![42u8; needed];
        let chunk_len = chunk_data.len() as u32;
        out.extend_from_slice(&chunk_len.to_be_bytes());
        let mut crc_buf = Vec::with_capacity(4 + needed);
        crc_buf.extend_from_slice(b"prVW");
        crc_buf.extend_from_slice(&chunk_data);
        let crc_val = crc32(&crc_buf);
        out.extend_from_slice(&crc_buf);
        out.extend_from_slice(&crc_val.to_be_bytes());
        out.extend_from_slice(&iend);
    }
    (raw_rgba, out)
}

#[test]
fn multi_frame_transport_two_large_pngs_regression() {
    use crate::desktop_model::PendingPreviewAccumulator;
    use crate::proto::ServerMsg;
    use crewdesk_proto::desktop_protocol::{GridServerMessage, MAX_FRAME_BYTES, fits_frame};
    use crewdesk_proto::image_preview::{ImagePreviewFrame, ImagePreviewView};

    let (raw1, png1) = make_random_png_525k(101);
    let (raw2, png2) = make_random_png_525k(202);

    assert!(
        png1.len() >= 525 * 1024,
        "png1 length must be >= 525 KiB: {}",
        png1.len()
    );
    assert!(
        png2.len() >= 525 * 1024,
        "png2 length must be >= 525 KiB: {}",
        png2.len()
    );
    assert!(
        png1.len() <= MAX_PNG_BYTES,
        "png1 length must be <= 600 KiB"
    );
    assert!(
        png2.len() <= MAX_PNG_BYTES,
        "png2 length must be <= 600 KiB"
    );

    let hash1 = format!("{:x}", Sha256::digest(&png1));
    let hash2 = format!("{:x}", Sha256::digest(&png2));

    // 1. Server store upsert
    let mut store = Store::default();
    let (id1, _) = store
        .upsert(1, hex_key(1), png1.clone(), 512, 256, hash1.clone())
        .expect("upsert 1");
    let (id2, _) = store
        .upsert(1, hex_key(2), png2.clone(), 512, 256, hash2.clone())
        .expect("upsert 2");
    assert_eq!(store.len(), 2);

    // 2. Both together in a single snapshot fail to fit in one 1 MiB frame
    let combined_snap = store.snapshot("epoch-1", 1 << 20);
    let single_msg = ServerMsg::Grid(Box::new(GridServerMessage::ImagePreviews(combined_snap)));
    assert!(
        !fits_frame(&single_msg, MAX_FRAME_BYTES),
        "combined 2x >=525k pngs must exceed 1 MiB frame"
    );

    // 3. Multi-frame transport: each frame sent individually passes fits_frame
    let frame1 = ImagePreviewFrame {
        daemon_epoch: "epoch-1".into(),
        revision: store.revision(),
        index: 0,
        count: 2,
        preview: ImagePreviewView {
            pane_id: 1,
            id: id1,
            revision: 1,
            width: 512,
            height: 256,
            sha256: hash1,
            png: png1,
        },
    };
    let frame2 = ImagePreviewFrame {
        daemon_epoch: "epoch-1".into(),
        revision: store.revision(),
        index: 1,
        count: 2,
        preview: ImagePreviewView {
            pane_id: 1,
            id: id2,
            revision: 1,
            width: 512,
            height: 256,
            sha256: hash2,
            png: png2,
        },
    };

    let msg1 = ServerMsg::Grid(Box::new(GridServerMessage::ImagePreviewPart(
        frame1.clone(),
    )));
    let msg2 = ServerMsg::Grid(Box::new(GridServerMessage::ImagePreviewPart(
        frame2.clone(),
    )));
    assert!(fits_frame(&msg1, MAX_FRAME_BYTES), "frame 1 must fit 1 MiB");
    assert!(fits_frame(&msg2, MAX_FRAME_BYTES), "frame 2 must fit 1 MiB");

    // 4. Client accumulation and atomic swap
    let mut acc = PendingPreviewAccumulator::new();
    let res0 = acc.ingest_frame(&frame1, MAX_TOTAL_STORE_BYTES);
    assert!(res0.is_none(), "incomplete revision never swaps");

    let res1 = acc.ingest_frame(&frame2, MAX_TOTAL_STORE_BYTES);
    let snapshot = res1.expect("complete revision swaps atomically");
    assert_eq!(
        snapshot.previews.len(),
        2,
        "both images retrieved after swap"
    );

    assert_eq!(snapshot.previews[0].width, 512);
    assert_eq!(snapshot.previews[0].height, 256);
    assert_eq!(
        snapshot.previews[0].image.pixels(),
        raw1.as_slice(),
        "raw bytes match decoded bytes 1"
    );

    assert_eq!(snapshot.previews[1].width, 512);
    assert_eq!(snapshot.previews[1].height, 256);
    assert_eq!(
        snapshot.previews[1].image.pixels(),
        raw2.as_slice(),
        "raw bytes match decoded bytes 2"
    );

    // 5. Incomplete revision is never shown
    let mut acc_incomplete = PendingPreviewAccumulator::new();
    let mut f_part = frame1.clone();
    f_part.revision = 3;
    assert!(
        acc_incomplete
            .ingest_frame(&f_part, MAX_TOTAL_STORE_BYTES)
            .is_none()
    );

    // 6. Newer revision drops stale pending buffer
    let mut f_newer = frame1.clone();
    f_newer.revision = 4;
    assert!(
        acc_incomplete
            .ingest_frame(&f_newer, MAX_TOTAL_STORE_BYTES)
            .is_none()
    );
    assert_eq!(
        acc_incomplete.revision, 4,
        "stale revision 3 dropped for revision 4"
    );

    // 7. Old snapshot path is unchanged
    let small_png = make_png(10, 10, [10, 20, 30, 255]);
    let s_hash = format!("{:x}", Sha256::digest(&small_png));
    let snap = Snapshot {
        daemon_epoch: "epoch-1".into(),
        revision: 1,
        previews: vec![ImagePreviewView {
            pane_id: 1,
            id: 1,
            revision: 1,
            width: 10,
            height: 10,
            sha256: s_hash,
            png: small_png,
        }],
    };
    assert!(snap.validate());
    let old_wire = ServerMsg::Grid(Box::new(GridServerMessage::ImagePreviews(snap)));
    assert!(fits_frame(&old_wire, MAX_FRAME_BYTES));
}

// ── image show, titles, quality limits ────────────────────────────────────────────

fn temp_png(name: &str, w: u32, h: u32) -> PathBuf {
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, make_png(w, h, [10, 20, 30, 255])).expect("write png");
    path
}

#[test]
fn a_hub_that_rejects_the_size_gets_one_retry_at_the_legacy_edge() {
    let path = temp_png("crewdesk_send_legacy.png", 1500, 300);
    let mut sizes = Vec::new();
    let sent = send_preview(3, &path, Some("t"), |request| {
        let crate::api::Request::ImagePreview { pane, w, h, .. } = request else {
            panic!("not a preview request");
        };
        assert_eq!(pane, 3);
        sizes.push((w, h));
        if w.max(h) > LEGACY_MAX_EDGE {
            Err(ApiError::new(
                "invalid_argument",
                "dimensions out of bounds",
            ))
        } else {
            Ok(json!({"accepted": true}))
        }
    })
    .expect("retried at 1024");
    assert_eq!(sizes, [(1500, 300), (1024, 205)]);
    assert_eq!((sent.width, sent.height), (1024, 205));
    assert_eq!(sent.reply["accepted"], true);

    // Any other refusal, or one for a preview already within 1024, is final.
    let mut calls = 0;
    let other = send_preview(3, &path, None, |_| {
        calls += 1;
        Err(ApiError::new("not_found", "pane p3 does not exist"))
    });
    assert!(matches!(other, Err(SendPreviewError::Hub(e)) if e.code == "not_found"));
    assert_eq!(calls, 1);
    let small = temp_png("crewdesk_send_small.png", 64, 64);
    let mut calls = 0;
    let refused = send_preview(3, &small, None, |_| {
        calls += 1;
        Err(ApiError::new(
            "invalid_argument",
            "dimensions out of bounds",
        ))
    });
    assert!(matches!(refused, Err(SendPreviewError::Hub(_))));
    assert_eq!(calls, 1);
    assert!(matches!(
        send_preview(
            3,
            Path::new("C:/definitely/missing.png"),
            None,
            |_| unreachable!()
        ),
        Err(SendPreviewError::Prepare(_))
    ));
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(small);
}

#[test]
fn show_cli_defaults_to_current_pane_and_file_name_title() {
    let path = temp_png("crewdesk_show_default.png", 8, 8);
    let args = vec![path.to_string_lossy().into_owned()];
    let spec = parse_show_cli(&args, Some(3), None).expect("spec");
    assert_eq!(spec.pane, 3);
    assert_eq!(spec.file_path, path);
    assert_eq!(spec.title.as_deref(), Some("crewdesk_show_default.png"));

    let args = vec![
        path.to_string_lossy().into_owned(),
        "--pane=p3".into(),
        "--title".into(),
        "  My shot  ".into(),
    ];
    let spec = parse_show_cli(&args, Some(3), None).expect("spec");
    assert_eq!(spec.title.as_deref(), Some("My shot"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn show_cli_rejects_other_panes_missing_env_and_bad_arguments() {
    let path = temp_png("crewdesk_show_reject.png", 8, 8);
    let p = path.to_string_lossy().into_owned();
    let err =
        parse_show_cli(&[p.clone(), "--pane".into(), "p2".into()], Some(1), None).unwrap_err();
    assert!(err.contains("--pane must equal CREWDESK_PANE_ID"), "{err}");
    let err = parse_show_cli(std::slice::from_ref(&p), None, None).unwrap_err();
    assert!(err.contains("CREWDESK_PANE_ID is not set"), "{err}");
    let err = parse_show_cli(&[], Some(1), None).unwrap_err();
    assert!(err.contains("usage"), "{err}");
    let err = parse_show_cli(&[p.clone(), "other.png".into()], Some(1), None).unwrap_err();
    assert!(err.contains("unexpected extra argument"), "{err}");
    let err = parse_show_cli(&[p.clone(), "--wat".into(), "x".into()], Some(1), None).unwrap_err();
    assert!(err.contains("unknown option"), "{err}");
    let err = parse_show_cli(&[p.clone(), "--title".into()], Some(1), None).unwrap_err();
    assert!(err.contains("missing value"), "{err}");
    let err = parse_show_cli(&["--pane".into(), "zz".into(), p], Some(1), None).unwrap_err();
    assert!(err.contains("pane ID"), "{err}");
    let dir = std::env::temp_dir();
    let err = parse_show_cli(&[dir.to_string_lossy().into_owned()], Some(1), None).unwrap_err();
    assert!(err.contains("regular file"), "{err}");
    let _ = std::fs::remove_file(path);
}

#[test]
fn show_cli_resolves_relative_paths_against_cwd() {
    let path = temp_png("crewdesk_show_rel.png", 8, 8);
    let dir = path.parent().expect("dir").to_path_buf();
    let spec = parse_show_cli(
        &["crewdesk_show_rel.png".into()],
        Some(1),
        Some(dir.as_path()),
    )
    .expect("spec");
    assert_eq!(spec.file_path, path);
    let err = parse_show_cli(&["crewdesk_show_rel.png".into()], Some(1), None).unwrap_err();
    assert!(err.contains("working directory"), "{err}");
    let _ = std::fs::remove_file(path);
}

#[test]
fn title_roundtrips_through_png_and_stays_valid_on_the_wire() {
    let rgba = [1u8, 2, 3, 255].repeat(16 * 16);
    let plain = encode_rgba8_to_png(16, 16, &rgba).expect("plain");
    assert_eq!(png_title(&plain), None);
    for title in ["shot.png", "螢幕截圖 2026-11-20.png"] {
        let png = encode_rgba8_to_png_titled(16, 16, &rgba, Some(title)).expect("titled");
        assert_eq!(png_title(&png).as_deref(), Some(title));
        let hash = format!("{:x}", Sha256::digest(&png));
        validate_image_payload(&png, 16, 16, &hash).expect("titled png is still a valid payload");
        let (w, h, decoded) = decode_to_rgba8(&png).expect("decode");
        assert_eq!((w, h), (16, 16));
        assert_eq!(decoded, rgba);
    }
    assert_eq!(clean_title("  \n\t "), None);
    assert_eq!(clean_title("a\u{7}b").as_deref(), Some("ab"));
    assert_eq!(
        clean_title(&"x".repeat(MAX_TITLE_CHARS + 50)).map(|t| t.chars().count()),
        Some(MAX_TITLE_CHARS)
    );
}

#[test]
fn noted_titles_are_looked_up_by_pane_and_id() {
    let rgba = [1u8, 2, 3, 255].repeat(4 * 4);
    let png = encode_rgba8_to_png_titled(4, 4, &rgba, Some("noted.png")).expect("png");
    assert_eq!(title_of(9_000_001, 7), None);
    note_png_title(9_000_001, 7, &png);
    assert_eq!(title_of(9_000_001, 7).as_deref(), Some("noted.png"));
    // A newer revision without a title clears it.
    let plain = encode_rgba8_to_png(4, 4, &rgba).expect("png");
    note_png_title(9_000_001, 7, &plain);
    assert_eq!(title_of(9_000_001, 7), None);
}

#[test]
fn prepare_titled_preview_keeps_wire_limits_and_uses_largest_allowed_edge() {
    let path = temp_png("crewdesk_show_1080p.png", 1920, 1080);
    let prepared = prepare_preview_titled(&path, Some("1080p.png")).expect("prepare");
    let edge = PREFERRED_MAX_EDGE.min(MAX_PREVIEW_DIMENSION);
    assert_eq!(prepared.width, edge);
    assert!(prepared.width <= MAX_PREVIEW_DIMENSION && prepared.height <= MAX_PREVIEW_DIMENSION);
    assert!(prepared.png.len() <= MAX_PNG_BYTES);
    assert_eq!(png_title(&prepared.png).as_deref(), Some("1080p.png"));
    validate_image_payload(
        &prepared.png,
        prepared.width,
        prepared.height,
        &prepared.sha256,
    )
    .expect("valid payload");
    // Whole base64 message plus JSON overhead stays inside one protocol frame.
    let base64_len = prepared.png.len().div_ceil(3) * 4;
    assert!(base64_len + 1024 <= crewdesk_proto::desktop_protocol::MAX_FRAME_BYTES as usize);
    let _ = std::fs::remove_file(path);
}

#[test]
fn candidate_edges_descend_from_the_preferred_edge() {
    assert_eq!(CANDIDATE_EDGES[0], PREFERRED_MAX_EDGE);
    assert!(CANDIDATE_EDGES.windows(2).all(|w| w[0] > w[1]));
    const { assert!(MAX_TOTAL_STORE_BYTES >= MAX_PNG_BYTES * 4) };
}

// ---- JPEG support ----

/// A 16x8 solid (200, 40, 40) JPEG (24 bpp, 4:2:0), written by GDI+.
const TINY_JPEG: [u8; 633] = [
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x01, 0x00, 0x60,
    0x00, 0x60, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06, 0x07, 0x06, 0x05, 0x08,
    0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0a, 0x0c, 0x14, 0x0d, 0x0c, 0x0b, 0x0b, 0x0c, 0x19, 0x12,
    0x13, 0x0f, 0x14, 0x1d, 0x1a, 0x1f, 0x1e, 0x1d, 0x1a, 0x1c, 0x1c, 0x20, 0x24, 0x2e, 0x27, 0x20,
    0x22, 0x2c, 0x23, 0x1c, 0x1c, 0x28, 0x37, 0x29, 0x2c, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1f, 0x27,
    0x39, 0x3d, 0x38, 0x32, 0x3c, 0x2e, 0x33, 0x34, 0x32, 0xff, 0xdb, 0x00, 0x43, 0x01, 0x09, 0x09,
    0x09, 0x0c, 0x0b, 0x0c, 0x18, 0x0d, 0x0d, 0x18, 0x32, 0x21, 0x1c, 0x21, 0x32, 0x32, 0x32, 0x32,
    0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32,
    0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32,
    0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0x32, 0xff, 0xc0,
    0x00, 0x11, 0x08, 0x00, 0x08, 0x00, 0x10, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11,
    0x01, 0xff, 0xc4, 0x00, 0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09,
    0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05,
    0x05, 0x04, 0x04, 0x00, 0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21,
    0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23,
    0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17,
    0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a,
    0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a,
    0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
    0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
    0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7,
    0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5,
    0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1,
    0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xc4, 0x00, 0x1f, 0x01, 0x00, 0x03,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x11, 0x00,
    0x02, 0x01, 0x02, 0x04, 0x04, 0x03, 0x04, 0x07, 0x05, 0x04, 0x04, 0x00, 0x01, 0x02, 0x77, 0x00,
    0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13,
    0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15,
    0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27,
    0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88,
    0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6,
    0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4,
    0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9,
    0xfa, 0xff, 0xda, 0x00, 0x0c, 0x03, 0x01, 0x00, 0x02, 0x11, 0x03, 0x11, 0x00, 0x3f, 0x00, 0xe5,
    0xe8, 0xa2, 0x8a, 0xf1, 0xcf, 0xd1, 0xcf, 0xff, 0xd9,
];

#[test]
fn decode_image_jpeg_small() {
    let (w, h, rgba) = decode_image_to_rgba8(&TINY_JPEG).expect("decode jpeg");
    assert_eq!((w, h), (16, 8));
    assert_eq!(rgba.len(), 16 * 8 * 4);
    for px in rgba.chunks_exact(4) {
        assert_eq!(px[3], 255);
        assert!((px[0] as i32 - 200).abs() < 16, "r {}", px[0]);
        assert!((px[1] as i32 - 40).abs() < 16, "g {}", px[1]);
        assert!((px[2] as i32 - 40).abs() < 16, "b {}", px[2]);
    }
}

#[test]
fn decode_image_png_still_works() {
    let (w, h, rgba) = decode_image_to_rgba8(&make_png(3, 2, [1, 2, 3, 4])).expect("decode png");
    assert_eq!((w, h), (3, 2));
    assert_eq!(&rgba[..4], &[1, 2, 3, 4]);
}

#[test]
fn decode_image_truncated_jpeg_is_error_not_panic() {
    for cut in [3, 20, 100, 300, TINY_JPEG.len() - 2] {
        // Either a clean error or (for a lenient decoder) a valid image; never a panic.
        let _ = decode_image_to_rgba8(&TINY_JPEG[..cut]);
    }
    assert!(decode_image_to_rgba8(&TINY_JPEG[..30]).is_err());
    assert!(decode_image_to_rgba8(&TINY_JPEG[..3]).is_err());
}

#[test]
fn decode_image_garbage_is_error() {
    assert!(decode_image_to_rgba8(b"").is_err());
    assert!(decode_image_to_rgba8(b"hello world, definitely not an image").is_err());
    let err = decode_image_to_rgba8(b"not a png at all").unwrap_err();
    assert!(err.contains("valid PNG signature"), "{err}");
    let mut noise = vec![0xff, 0xd8, 0xff];
    noise.extend((0..2000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8));
    assert!(decode_image_to_rgba8(&noise).is_err());
}

#[test]
fn decode_image_jpeg_oversize_header_rejected_before_decode() {
    // Patch the SOF0 height/width of the tiny JPEG to 65535 x 65535: header-only rejection.
    let mut data = TINY_JPEG.to_vec();
    let sof = data
        .windows(2)
        .position(|w| w == [0xff, 0xc0])
        .expect("SOF0 marker");
    // marker(2) length(2) precision(1) height(2) width(2)
    data[sof + 5..sof + 9].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    let err = decode_image_to_rgba8(&data).unwrap_err();
    assert!(
        err.contains("exceed") || err.contains("invalid JPEG"),
        "{err}"
    );
}

#[test]
fn prepare_preview_bytes_key_and_size() {
    let png = make_png(40, 20, [9, 8, 7, 255]);
    let a = prepare_preview_bytes("https://example.com/a.png", &png, None, 1024).expect("a");
    let b = prepare_preview_bytes("https://example.com/a.png", &png, Some("t"), 1024).expect("b");
    let c = prepare_preview_bytes("https://example.com/b.png", &png, None, 1024).expect("c");
    assert_eq!(a.key, b.key);
    assert_ne!(a.key, c.key);
    assert_eq!(
        a.key,
        format!("{:x}", Sha256::digest(b"https://example.com/a.png"))
    );
    assert!(is_canonical_hex_key(&a.key));
    assert!(a.png.len() <= MAX_PNG_BYTES);
    assert_eq!((a.width, a.height), (40, 20));
    let jpeg = prepare_preview_bytes("k", &TINY_JPEG, None, 1024).expect("jpeg");
    assert_eq!((jpeg.width, jpeg.height), (16, 8));
    assert!(jpeg.png.starts_with(b"\x89PNG"));
    assert!(jpeg.png.len() <= MAX_PNG_BYTES);
    assert!(prepare_preview_bytes("k", b"junk", None, 1024).is_err());
}

#[test]
fn prepare_preview_capped_reads_jpg_file_with_path_key() {
    let dir = std::env::temp_dir().join(format!("crewdesk_jpg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("pic.jpg");
    std::fs::write(&path, TINY_JPEG).expect("write jpg");
    let prepared = prepare_preview_capped(&path, Some("jpg"), 1024).expect("prepare jpg");
    assert_eq!((prepared.width, prepared.height), (16, 8));
    let canonical = path.canonicalize().expect("canonical");
    assert_eq!(
        prepared.key,
        format!(
            "{:x}",
            Sha256::digest(canonical.to_string_lossy().as_bytes())
        )
    );
    assert_eq!(png_title(&prepared.png).as_deref(), Some("jpg"));
    let _ = std::fs::remove_dir_all(&dir);
}
