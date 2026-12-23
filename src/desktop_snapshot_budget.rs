use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// In-place pane exports can read arbitrary history offsets with the same
    /// cell and wrapping results as a configured copy (bdf73a9).
    #[test]
    fn prop_desktop_offset_reads_match_a_scrolled_screen_copy(
        rows in 2u16..7,
        cols in 6u16..12,
        lines in prop::collection::vec("[a-z字]{1,18}", 6..20),
        offset in 0usize..40,
    ) {
        let mut parser = vt100::Parser::new(rows, cols, 30);
        parser.process(lines.join("\r\n").as_bytes());
        parser.screen_mut().set_scrollback(2);
        let screen = parser.screen();
        let saved = screen.scrollback();
        let mut copy = screen.clone();
        copy.set_scrollback(offset);
        for row in 0..rows {
            prop_assert_eq!(screen.row_wrapped_at(offset, row), copy.row_wrapped(row));
            for col in 0..cols {
                prop_assert_eq!(screen.cell_at(offset, row, col), copy.cell(row, col));
            }
        }
        prop_assert_eq!(screen.scrollback(), saved);
    }
}

#[test]
fn empty_history_capacity_does_not_consume_the_snapshot_clone_budget() {
    let small = vt100::Parser::new(24, 80, 0);
    let large = vt100::Parser::new(24, 80, 10_000);
    assert_eq!(
        small.screen().estimated_clone_bytes(),
        large.screen().estimated_clone_bytes()
    );
    assert_eq!(large.screen().retained_scrollback_rows(), 0);
}

#[test]
fn offset_accessors_match_a_scrolled_clone_without_moving_the_offset() {
    let mut parser = vt100::Parser::new(3, 8, 20);
    for line in 0..12 {
        parser.process(format!("row {line} and more\r\n").as_bytes());
    }
    parser.process("寬字a\u{301}".as_bytes());
    parser.screen_mut().set_scrollback(2);
    let available = parser.screen().retained_scrollback_rows();
    assert!(available > 4);
    for offset in [0, 1, 3, available, available + 5, usize::MAX] {
        let mut copy = parser.screen().clone();
        copy.set_scrollback(offset);
        for row in 0..4 {
            assert_eq!(
                parser.screen().row_wrapped_at(offset, row),
                copy.row_wrapped(row),
                "offset {offset} row {row}"
            );
            for col in 0..9 {
                assert_eq!(
                    parser.screen().cell_at(offset, row, col),
                    copy.cell(row, col),
                    "offset {offset} row {row} col {col}"
                );
            }
        }
    }
    assert_eq!(parser.screen().scrollback(), 2);
}

#[test]
fn retained_history_preserves_old_width_in_the_clone_estimate_after_resize() {
    let mut wide = vt100::Parser::new(2, 200, 100);
    wide.process(b"one\r\ntwo\r\nthree\r\nfour\r\n");
    assert!(wide.screen().retained_scrollback_rows() > 0);
    wide.screen_mut().set_size(2, 10);
    let narrow = vt100::Parser::new(2, 10, 100);
    assert!(wide.screen().estimated_clone_bytes() > narrow.screen().estimated_clone_bytes());
    let before = wide.screen().scrollback();
    let mut copy = wide.screen().clone();
    copy.set_scrollback(usize::MAX);
    assert_eq!(wide.screen().scrollback(), before);
    assert!(copy.scrollback() > 0);
}
