//! The counted sizes equal serde_json's, and validating a frame no longer serializes it.
use super::*;

struct Rng(u64);

impl Rng {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % bound
    }
}

fn color(rng: &mut Rng) -> GridColor {
    let mut byte = |limit| rng.next(limit) as u8;
    match byte(3) {
        0 => GridColor::Default,
        1 => GridColor::Indexed(byte(256)),
        _ => GridColor::Rgb(byte(256), byte(11), byte(101)),
    }
}

/// Every ASCII byte, including each one JSON escapes, and some multi-byte text.
fn text(rng: &mut Rng) -> String {
    let extra = ['é', '中', '🦀', '\u{2028}', '\u{301}'];
    (0..rng.next(4))
        .map(|_| match rng.next(4) {
            0 => extra[rng.next(extra.len() as u64) as usize],
            _ => char::from(rng.next(128) as u8),
        })
        .collect()
}

fn cell(rng: &mut Rng) -> GridCell {
    GridCell {
        text: text(rng),
        width: [0, 1, 2, 10, 255][rng.next(5) as usize],
        fg: color(rng),
        bg: color(rng),
        attrs: GridAttrs {
            bold: rng.next(2) == 0,
            dim: rng.next(2) == 0,
            italic: rng.next(2) == 0,
            underline: rng.next(2) == 0,
            inverse: rng.next(2) == 0,
        },
    }
}

fn frame(rng: &mut Rng) -> GridFrame {
    let panes = (0..rng.next(4))
        .map(|pane_id| PaneGrid {
            pane_id,
            grid_epoch: rng.next(u64::MAX),
            revision: u64::MAX,
            rows: 3,
            cols: 9,
            cursor: GridCursor {
                row: 0,
                col: 0,
                visible: true,
                shape: CursorShape::Block,
                blink: false,
            },
            modes: GridModes::default(),
            history: HistoryInfo::default(),
            row_data: (0..rng.next(4))
                .map(|row| GridRow {
                    row: if row == 0 { 0 } else { u16::MAX },
                    wrapped: rng.next(2) == 0,
                    cells: (0..rng.next(10)).map(|_| cell(rng)).collect(),
                })
                .collect(),
        })
        .collect();
    GridFrame {
        daemon_epoch: text(rng),
        view_revision: [0, 9, 10, 12_345, u64::MAX][rng.next(5) as usize],
        viewport: Viewport { cols: 80, rows: 24 },
        workspaces: vec![WorkspaceMeta {
            workspace_id: 1,
            name: text(rng),
        }],
        tabs: Vec::new(),
        pane_metadata: Vec::new(),
        active_workspace: Some(1),
        active_tab: None,
        active_pane: None,
        focus: FocusState::default(),
        layouts: Vec::new(),
        panes,
    }
}

#[test]
fn counted_sizes_equal_serialized_sizes() {
    let mut rng = Rng(7);
    for case in 0..2_000 {
        let frame = frame(&mut rng);
        let header = frame.header();
        let serialized = serde_json::to_vec(&frame).unwrap().len();
        assert_eq!(
            frame_len(&frame, &header, usize::MAX),
            Ok(serialized),
            "case {case}: {frame:?}"
        );
        assert_eq!(frame_len(&frame, &header, serialized), Ok(serialized));
        assert_eq!(
            frame_len(&frame, &header, serialized - 1),
            Err(GridError::LimitExceeded)
        );
        for row in frame.panes.iter().flat_map(|pane| &pane.row_data) {
            assert_eq!(row_len(row), serde_json::to_vec(row).unwrap().len());
        }
    }
}

#[test]
fn validating_a_frame_serializes_only_its_header() {
    let cells = vec![GridCell::default(); 160];
    let pane = PaneGrid {
        pane_id: 1,
        grid_epoch: 1,
        revision: 1,
        rows: 50,
        cols: 160,
        cursor: GridCursor {
            row: 0,
            col: 0,
            visible: true,
            shape: CursorShape::Block,
            blink: false,
        },
        modes: GridModes::default(),
        history: HistoryInfo::default(),
        row_data: (0..50)
            .map(|row| GridRow {
                row,
                wrapped: false,
                cells: cells.clone(),
            })
            .collect(),
    };
    let frame = GridFrame {
        daemon_epoch: "epoch".into(),
        view_revision: 1,
        viewport: Viewport {
            cols: 160,
            rows: 50,
        },
        workspaces: vec![WorkspaceMeta {
            workspace_id: 1,
            name: "w".into(),
        }],
        tabs: vec![TabMeta {
            tab_id: 1,
            workspace_id: 1,
            title: "t".into(),
            state: None,
        }],
        pane_metadata: Vec::new(),
        active_workspace: Some(1),
        active_tab: Some(1),
        active_pane: Some(1),
        focus: FocusState::default(),
        layouts: vec![PaneRect {
            pane_id: 1,
            tab_id: 1,
            row: 0,
            col: 0,
            rows: 50,
            cols: 160,
        }],
        panes: vec![pane],
    };
    let limits = GridLimits::default();
    let before = ENCODED_BYTES.with(|bytes| bytes.get());
    let size = frame.validate_with_encoded_size(&limits).unwrap();
    let encoded = ENCODED_BYTES.with(|bytes| bytes.get()) - before;
    assert_eq!(size, serde_json::to_vec(&frame).unwrap().len());
    assert!(size > 500_000 && encoded < 2_000, "{encoded} of {size}");
}

#[test]
fn a_sized_message_is_applied_without_serializing_it_again() {
    let mut assembler =
        TransactionAssembler::new("epoch".into(), GridLimits::default()).unwrap();
    let limits = GridLimits::default();
    let mut frame = frame(&mut Rng(3));
    frame.daemon_epoch = "epoch".into();
    frame.panes.clear();
    frame.active_workspace = Some(1);
    let messages = full_transaction(&frame, 1, 1, &limits).unwrap().messages;
    let mut received = 0;
    for message in messages {
        let bytes = serde_json::to_vec(&message).unwrap().len();
        let before = ENCODED_BYTES.with(|count| count.get());
        assembler.push_received(message, bytes).unwrap();
        received += ENCODED_BYTES.with(|count| count.get()) - before;
    }
    assert_eq!(assembler.current().unwrap().frame, frame);
    // Only the committed frame's skeleton is measured, once.
    assert_eq!(received, serde_json::to_vec(&frame).unwrap().len());
    // The stated length is held to the same frame limit as a measured one.
    let begin = full_transaction(&frame, 2, 1, &limits).unwrap().messages[0].clone();
    assert_eq!(
        assembler.push_received(begin, limits.frame_bytes as usize),
        Err(GridError::LimitExceeded)
    );
    assert!(assembler.is_stale());
}
