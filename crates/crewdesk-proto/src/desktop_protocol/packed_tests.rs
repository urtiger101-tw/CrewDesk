//! Packed cells are lossless, and over random frame sequences a receiver of compact patches
//! holds exactly the frame a receiver of plain ones and the sender hold.
use super::*;

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % bound
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u64) as usize]
    }
}

/// Few styles, so runs both merge and break.
fn style(rng: &mut Rng) -> GridCell {
    GridCell {
        fg: rng.pick(&[
            GridColor::Default,
            GridColor::Default,
            GridColor::Indexed(2),
            GridColor::Rgb(215, 119, 87),
        ]),
        bg: rng.pick(&[
            GridColor::Default,
            GridColor::Default,
            GridColor::Indexed(4),
        ]),
        attrs: GridAttrs {
            bold: rng.chance(8),
            dim: rng.chance(8),
            italic: rng.chance(8),
            underline: rng.chance(8),
            inverse: rng.chance(8),
        },
        ..GridCell::default()
    }
}

/// A valid row: blanks, spaces, narrow text, clusters, and wide pairs whose second cell is
/// usually, but not always, the terminal's unstyled one.
fn row_cells(rng: &mut Rng, cols: usize) -> Vec<GridCell> {
    let mut cells = Vec::with_capacity(cols);
    let mut current = style(rng);
    while cells.len() < cols {
        if rng.chance(4) {
            current = style(rng);
        }
        let mut cell = current.clone();
        match rng.below(8) {
            0 => {}
            1 if cols - cells.len() >= 2 => {
                cell.text = rng.pick(&["中", "界", "e\u{301}中"]).into();
                cell.width = 2;
                cells.push(cell);
                let mut second = if rng.chance(4) {
                    style(rng)
                } else {
                    GridCell::default()
                };
                second.width = 0;
                cells.push(second);
                continue;
            }
            2 => cell.text = rng.pick(&["a\u{301}", "👍\u{fe0f}", "ab"]).into(),
            _ => cell.text = rng.pick(&[" ", "a", "b", "\"", "\\", "é", "─"]).into(),
        }
        cells.push(cell);
    }
    cells
}

fn pane(rng: &mut Rng, id: u64, epoch: u64, rows: u16, cols: u16) -> PaneGrid {
    PaneGrid {
        pane_id: id,
        grid_epoch: epoch,
        revision: 1,
        rows,
        cols,
        cursor: GridCursor {
            row: 0,
            col: 0,
            visible: true,
            shape: CursorShape::Block,
            blink: false,
        },
        modes: GridModes::default(),
        history: HistoryInfo {
            epoch: 1,
            available_rows: 0,
        },
        row_data: (0..rows)
            .map(|row| GridRow {
                row,
                wrapped: rng.chance(5),
                cells: row_cells(rng, usize::from(cols)),
            })
            .collect(),
    }
}

/// Lay `panes` side by side and keep the header consistent with them.
fn arrange(frame: &mut GridFrame) {
    let mut col = 0;
    frame.layouts = frame
        .panes
        .iter()
        .map(|pane| {
            let rect = PaneRect {
                pane_id: pane.pane_id,
                tab_id: 1,
                row: 0,
                col,
                rows: pane.rows,
                cols: pane.cols,
            };
            col += pane.cols;
            rect
        })
        .collect();
    frame.pane_metadata = frame
        .pane_metadata
        .drain(..)
        .filter(|meta| frame.panes.iter().any(|pane| pane.pane_id == meta.pane_id))
        .collect();
    if !frame
        .panes
        .iter()
        .any(|pane| Some(pane.pane_id) == frame.active_pane)
    {
        frame.active_pane = frame.panes.first().map(|pane| pane.pane_id);
    }
}

fn first_frame(rng: &mut Rng) -> GridFrame {
    let mut frame = GridFrame {
        daemon_epoch: "epoch".into(),
        view_revision: 1,
        viewport: Viewport {
            cols: 400,
            rows: 24,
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
        pane_metadata: vec![PaneMeta {
            pane_id: 1,
            title: "one".into(),
            agent: None,
            state: PaneState::Idle,
            autofocus: true,
        }],
        active_workspace: Some(1),
        active_tab: Some(1),
        active_pane: Some(1),
        focus: FocusState::default(),
        layouts: Vec::new(),
        panes: vec![pane(rng, 1, 1, 6, 40), pane(rng, 2, 1, 6, 40)],
    };
    arrange(&mut frame);
    frame
}

/// One random step of what a hub can publish after `frame`.
fn step(rng: &mut Rng, frame: &mut GridFrame, next_id: &mut u64) {
    frame.view_revision += 1;
    for pane in &mut frame.panes {
        pane.revision += 1;
    }
    for _ in 0..1 + rng.below(4) {
        match rng.below(12) {
            0 if frame.panes.len() < 4 => {
                *next_id += 1;
                let added = pane(rng, *next_id, 1, 4, 30);
                frame.panes.push(added);
                arrange(frame);
            }
            1 if frame.panes.len() > 1 => {
                let index = rng.below(frame.panes.len() as u64) as usize;
                frame.panes.remove(index);
                arrange(frame);
            }
            2 => {
                // A resize or screen switch: a new grid epoch and a whole replacement.
                let index = rng.below(frame.panes.len() as u64) as usize;
                let old = &frame.panes[index];
                let (id, epoch, revision) = (old.pane_id, old.grid_epoch + 1, old.revision);
                let rows = 3 + rng.below(5) as u16;
                let cols = 20 + rng.below(60) as u16;
                frame.panes[index] = pane(rng, id, epoch, rows, cols);
                frame.panes[index].revision = revision;
                arrange(frame);
            }
            3 => frame.tabs[0].title = format!("t{}", rng.below(5)),
            4 => frame.workspaces[0].name = format!("w{}", rng.below(5)),
            5 => {
                if let Some(meta) = frame.pane_metadata.first_mut() {
                    meta.state = rng.pick(&[PaneState::Idle, PaneState::Working]);
                }
            }
            6 => {
                let index = rng.below(frame.panes.len() as u64) as usize;
                let pane = &mut frame.panes[index];
                // Scroll: every row moves up and a new one appears.
                pane.row_data.remove(0);
                pane.row_data.push(GridRow {
                    row: 0,
                    wrapped: false,
                    cells: row_cells(rng, usize::from(pane.cols)),
                });
                for (row, data) in pane.row_data.iter_mut().enumerate() {
                    data.row = row as u16;
                }
                pane.history.available_rows += 1;
            }
            7 => {
                let index = rng.below(frame.panes.len() as u64) as usize;
                let pane = &mut frame.panes[index];
                pane.cursor.row = rng.below(u64::from(pane.rows)) as u16;
                pane.cursor.col = rng.below(u64::from(pane.cols)) as u16;
                pane.modes.bracketed_paste = rng.chance(2);
            }
            8 => {
                let index = rng.below(frame.panes.len() as u64) as usize;
                let row = rng.below(u64::from(frame.panes[index].rows)) as usize;
                let wrapped = &mut frame.panes[index].row_data[row].wrapped;
                *wrapped = !*wrapped;
            }
            _ => {
                let index = rng.below(frame.panes.len() as u64) as usize;
                let pane = &mut frame.panes[index];
                let row = rng.below(u64::from(pane.rows)) as usize;
                pane.row_data[row].cells = row_cells(rng, usize::from(pane.cols));
            }
        }
    }
}

fn apply(receiver: &mut TransactionAssembler, transaction: &DisplayTransaction) {
    let mut applied = None;
    for message in transaction.messages.clone() {
        // Through the wire: what arrives is what serde reads back.
        let bytes = serde_json::to_vec(&message).unwrap();
        let decoded: GridServerMessage = serde_json::from_slice(&bytes).unwrap();
        applied = receiver.push_received(decoded, bytes.len()).unwrap();
    }
    assert!(applied.is_some());
}

#[test]
fn packed_cells_unpack_to_the_same_cells() {
    let mut rng = Rng(11);
    for case in 0..3_000 {
        let cols = 1 + rng.below(90) as usize;
        let all = row_cells(&mut rng, cols);
        let start = rng.below(cols as u64) as usize;
        for cells in [&all[..], &all[start..]] {
            let span = GridSpan {
                pane_id: 3,
                row: 2,
                col: 1,
                wrapped: case % 2 == 0,
                cells: cells.to_vec(),
            };
            let bytes = serde_json::to_vec(&PackedSpan::pack(&span)).unwrap();
            let packed: PackedSpan = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(packed.unpack(cols), Ok(span), "case {case}");
        }
    }
}

#[test]
fn packed_spans_cannot_expand_past_a_row() {
    for run in [r#"{"n":65535}"#, r#"{"t":"abcde"}"#, r#"{"d":"中中中"}"#] {
        let span: PackedSpan =
            serde_json::from_str(&format!(r#"{{"p":1,"r":0,"x":[{run}]}}"#)).unwrap();
        assert_eq!(span.unpack(4), Err(GridError::InvalidGeometry), "{run}");
    }
    for run in [r#"{}"#, r#"{"t":"a","n":1}"#] {
        let span: PackedSpan =
            serde_json::from_str(&format!(r#"{{"p":1,"r":0,"x":[{run}]}}"#)).unwrap();
        assert_eq!(span.unpack(4), Err(GridError::InvalidCell), "{run}");
    }
}

#[test]
fn random_compact_patches_hold_the_same_frame_as_plain_patches_and_fulls() {
    // Small frames force rows and transactions to split into several chunks.
    let small = GridLimits {
        frame_bytes: 4096,
        ..GridLimits::default()
    };
    for (seed, limits) in (0..24).zip([GridLimits::default(), small].into_iter().cycle()) {
        let mut rng = Rng(seed);
        let mut frame = first_frame(&mut rng);
        let mut next_id = 2;
        let mut plain = TransactionAssembler::new("epoch".into(), limits.clone()).unwrap();
        let mut compact = TransactionAssembler::new("epoch".into(), limits.clone()).unwrap();
        frame.validate(&limits).unwrap();
        apply(
            &mut plain,
            &full_transaction_prevalidated(&frame, 1, 1, &limits).unwrap(),
        );
        apply(
            &mut compact,
            &compact_full_transaction_prevalidated(&frame, 1, 1, &limits).unwrap(),
        );
        for seq in 2..60 {
            let previous = frame.clone();
            step(&mut rng, &mut frame, &mut next_id);
            frame.validate(&limits).unwrap();
            let patch = patch_transaction_prevalidated(&previous, &frame, 1, seq, seq - 1, &limits)
                .unwrap();
            let packed =
                compact_patch_transaction_prevalidated(&previous, &frame, 1, seq, seq - 1, &limits)
                    .unwrap();
            assert!(packed.wire_bytes <= patch.wire_bytes);
            apply(&mut plain, &patch);
            apply(&mut compact, &packed);
            let held = &compact.current().unwrap().frame;
            assert_eq!(held, &frame, "seed {seed} seq {seq}");
            assert_eq!(&plain.current().unwrap().frame, held);
        }
        // A fresh receiver given only the last frame agrees with the patched ones.
        let mut fresh = TransactionAssembler::new("epoch".into(), limits.clone()).unwrap();
        apply(
            &mut fresh,
            &compact_full_transaction_prevalidated(&frame, 2, 1, &limits).unwrap(),
        );
        assert_eq!(fresh.current().unwrap().frame, frame, "seed {seed}");
    }
}

#[test]
fn a_compact_patch_omits_unchanged_lists_and_pane_headers() {
    let mut rng = Rng(5);
    let previous = first_frame(&mut rng);
    let mut next = previous.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    next.panes[0].row_data[0].cells[0] = GridCell {
        text: "Z".into(),
        ..GridCell::default()
    };
    next.panes[0].row_data[0].cells[1] = GridCell::default();
    let limits = GridLimits::default();
    let tx = compact_patch_transaction_prevalidated(&previous, &next, 1, 2, 1, &limits).unwrap();
    let Some(GridServerMessage::PackedBegin(begin)) = tx.messages.first() else {
        panic!("{:?}", tx.messages.first());
    };
    assert_eq!(
        (
            &begin.workspaces,
            &begin.tabs,
            &begin.pane_metadata,
            &begin.layouts
        ),
        (&None, &None, &None, &None)
    );
    assert!(matches!(begin.panes[1], PackedPane::Kept(2)));
    assert!(matches!(&begin.panes[0], PackedPane::Header(header) if header.revision == 2));
    // A receiver with nothing to restore them from refuses.
    let mut empty = TransactionAssembler::new("epoch".into(), limits).unwrap();
    assert_eq!(
        empty.push(tx.messages[0].clone()),
        Err(GridError::WrongBase)
    );
}
