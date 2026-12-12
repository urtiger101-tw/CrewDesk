//! Public-parser regressions for ConPTY's cursor movement and logical-line reflow.

use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..crate::property_tests::config() })]

    #[test]
    fn prop_invariant_terminal_grid_bounds_after_writes_controls_and_resizes(
        steps in prop::collection::vec((0usize..14, 1u16..=8, 2u16..=16), 1..=48),
    ) {
        let mut parser = vt100::Parser::new(5, 8, 16);
        let controls = [
            "ab界c", "\u{301}", "\r\n", "\x1b[2;4H", "\x1b[2;5r", "\x1b[?6h", "\x1b[?6l",
            "\x1b7", "\x1b8", "\x1b[?1049h", "\x1b[?1049l", "\x1b[2J", "\x1bM",
        ];
        for (index, rows, cols) in steps {
            if let Some(control) = controls.get(index) {
                parser.process(control.as_bytes());
            } else {
                parser.screen_mut().set_size(rows, cols);
                prop_assert_eq!(parser.screen().size(), (rows, cols));
            }
            let screen = parser.screen();
            let (rows, cols) = screen.size();
            let (cursor_row, cursor_col) = screen.cursor_position();
            // Exactly `cols` is allowed for a delayed wrap.
            prop_assert!(cursor_row < rows && cursor_col <= cols);
            for row in 0..rows {
                for col in 0..cols {
                    let cell = screen.cell(row, col);
                    prop_assert!(cell.is_some(), "missing in-bounds cell ({row}, {col})");
                }
                prop_assert!(screen.cell(row, cols).is_none());
            }
            prop_assert!(screen.cell(rows, 0).is_none());
        }
    }
}

#[test]
fn counterexample_terminal_width_one_accepts_a_wide_character() {
    let mut parser = vt100::Parser::new(2, 2, 0);
    parser.screen_mut().set_size(2, 1);
    assert_eq!(parser.screen().size(), (2, 1));
    parser.process("界".as_bytes());
    assert_eq!(parser.screen().size(), (2, 1));
}

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Back-tab follows the terminal's eight-column stops and cancels delayed
    /// line wrapping when its CSI arrives in multiple reads (de0ff0a).
    #[test]
    fn prop_terminal_backtab_moves_to_previous_stop(
        width in 9u16..96,
        offset in 0u16..96,
        stops in 0u16..18,
        split in 0usize..6,
    ) {
        let column = offset % width;
        let mut parser = vt100::Parser::new(3, width, 0);
        parser.process(format!("\x1b[2;{}H", column + 1).as_bytes());
        let sequence = format!("\x1b[{stops}Z");
        let split = split.min(sequence.len());
        parser.process(&sequence.as_bytes()[..split]);
        parser.process(&sequence.as_bytes()[split..]);
        let previous = column.saturating_sub(1) / 8;
        let expected = previous.saturating_sub(stops.max(1) - 1) * 8;
        prop_assert_eq!(parser.screen().cursor_position(), (1, expected));
    }

    /// Shrinking the main screen preserves the cursor line and puts precisely
    /// the clipped upper rows into history (6768f1e).
    #[test]
    fn prop_terminal_height_shrink_keeps_the_cursor_and_history(
        rows in 4u16..24,
        shrink in 0u16..24,
        prefix in "[a-z]{1,6}",
    ) {
        let kept = 1 + shrink % (rows - 1);
        let lines: Vec<_> = (0..rows).map(|row| format!("{prefix}{row:02}")).collect();
        let mut parser = vt100::Parser::new(rows, 16, 32);
        parser.process(lines.join("\r\n").as_bytes());
        parser.screen_mut().set_size(kept, 16);
        prop_assert_eq!(parser.screen().contents(), lines[usize::from(rows - kept)..].join("\n"));
        prop_assert_eq!(parser.screen().cursor_position(), (kept - 1, prefix.len() as u16 + 2));
        parser.screen_mut().set_scrollback(usize::MAX);
        prop_assert_eq!(parser.screen().scrollback(), usize::from(rows - kept));
    }

    /// Widening a viewport ending in a short prompt must retain the old top
    /// logical line, even if the first part of that line was in history (6768f1e).
    #[test]
    fn prop_terminal_widening_keeps_top_logical_line(
        narrow in 4u16..16,
        tail in 1u16..4,
        first in "[a-z]",
        second in "[A-Z]",
    ) {
        let line_len = usize::from(narrow + tail);
        let text = format!("{}\r\n{}\r\n> ", first.repeat(line_len), second.repeat(line_len));
        let mut parser = vt100::Parser::new(4, narrow, 16);
        parser.process(text.as_bytes());
        let screen = parser.screen().contents();
        let first_tail = first.repeat(usize::from(tail));
        prop_assert_eq!(screen.lines().next(), Some(first_tail.as_str()));
        parser.screen_mut().set_size(4, narrow + tail + 1);
        prop_assert_eq!(parser.screen().contents(), text.replace("\r\n", "\n"));
        prop_assert_eq!(parser.screen().cursor_position(), (2, 2));
    }
}

#[test]
fn conpty_backward_tabs_keep_the_composer_text_contiguous() {
    let mut parser = vt100::Parser::new(30, 123, 0);
    parser.process(b"\x1b[11;1H> verify sample phrase, append main, rep");
    // This redraw updates a status row and returns to the composer with two
    // backward tab stops. A pipe read can end in the middle of that sequence.
    parser.process(b"\x1b[?25l\x1b[10A\x08\x08\x08\x1b[90m (status update)\x1b[m");
    parser.process(b"\n\n\n\n\n\n\n\n\n\n\x1b[2");
    parser.process(b"Z\x1b[?25hlace local bin.");
    assert_eq!(
        parser.screen().contents().lines().nth(10),
        Some("> verify sample phrase, append main, replace local bin.")
    );
}

#[test]
fn conpty_backward_tabs_use_default_stops_and_cancel_pending_wrap() {
    for (start, sequence, expected) in [
        (17, b"\x1b[Z".as_slice(), 16),
        (16, b"\x1b[0Z".as_slice(), 8),
        (16, b"\x1b[2Z".as_slice(), 0),
        (1, b"\x1b[65535Z".as_slice(), 0),
    ] {
        let mut parser = vt100::Parser::new(3, 25, 0);
        parser.process(format!("\x1b[2;{}H", start + 1).as_bytes());
        parser.process(sequence);
        assert_eq!(parser.screen().cursor_position(), (1, expected));
    }
    let mut parser = vt100::Parser::new(3, 25, 0);
    parser.process(b"abcdefghijklmnopqrstuvwxy\x1b[Z!");
    assert_eq!(parser.screen().contents(), "abcdefghijklmnop!rstuvwxy");
}

#[test]
fn recorded_conpty_reorder_reflows_before_host_cursor_update() {
    // Pane 3 output from reorder-preserved-trace-34. OSC titles and terminal
    // queries are retained: they must not create or erase any screen rows.
    let mut parser = vt100::Parser::new(13, 36, 64);
    for chunk in [
        "\x1b[1t",
        "\x1b[6n\x1b[c\x1b[?1004h\x1b[?9001h",
        "\x1b[1;1H",
        "\x1b[?7l",
        "\x1b[?7h",
        "Microsoft Windows [Version 10.0.19045.6466]",
        "\r\n(c) Microsoft Corporation. 著作權所有，並保留一切權利。\r\n",
        "\r\n",
        "D:\\CrewDesk>",
        "\x1b[6;13Hset \"REORDER_VALUE=p3\"&echo READY_p3\x1b[7;13H",
        "\x1b[7;13H",
        "\r\n",
        "\x1b]0;\\\\?\\D:\\CrewDesk\\target\\debug\\crewdesk-cli.exe - set  \"REORDER_VALUE=p3\"\x1b\\",
        "\x1b]0;\\\\?\\D:\\CrewDesk\\target\\debug\\crewdesk-cli.exe\x1b\\\x1b]0;\\\\?\\D:\\CrewDesk\\target\\debug\\crewdesk-cli.exe - echo  READY_p3\x1b\\",
        "READY_p3\r\n\x1b]0;\\\\?\\D:\\CrewDesk\\target\\debug\\crewdesk-cli.exe\x1b\\",
        "\r\n",
        "D:\\CrewDesk>",
    ] {
        parser.process(chunk.as_bytes());
    }
    assert_eq!(parser.screen().cursor_position(), (9, 12));
    assert!(parser.screen().row_wrapped(0));
    assert!(parser.screen().row_wrapped(2));
    assert!(parser.screen().row_wrapped(5));

    // Repositioning a pane can repeat its dimensions before the actual widen.
    parser.screen_mut().set_size(13, 36);
    parser.screen_mut().set_size(29, 120);
    assert_eq!(parser.screen().cursor_position(), (6, 12));
    for chunk in [
        "\x1b[7;13Hecho KEPT_%REORDER_VALUE%\x1b[7;38H",
        "\x1b[7;38H",
        "\r\n",
        "\x1b]0;\\\\?\\D:\\CrewDesk\\target\\debug\\crewdesk-cli.exe - echo  KEPT_p3\x1b\\KEPT_p3\r\n",
        "\x1b]0;\\\\?\\D:\\CrewDesk\\target\\debug\\crewdesk-cli.exe\x1b\\",
        "\r\n",
        "D:\\CrewDesk>",
        "\x1b[6n",
        "\x1b[10;13H",
    ] {
        parser.process(chunk.as_bytes());
    }
    assert_eq!(
        parser.screen().contents(),
        concat!(
            "Microsoft Windows [Version 10.0.19045.6466]\n",
            "(c) Microsoft Corporation. 著作權所有，並保留一切權利。\n\n",
            "D:\\CrewDesk>set \"REORDER_VALUE=p3\"&echo READY_p3\n",
            "READY_p3\n\n",
            "D:\\CrewDesk>echo KEPT_%REORDER_VALUE%\n",
            "KEPT_p3\n\nD:\\CrewDesk>"
        )
    );
    assert_eq!(parser.screen().cursor_position(), (9, 12));
    assert!(
        parser
            .screen()
            .contents()
            .lines()
            .any(|line| line == "KEPT_p3")
    );
}

#[test]
fn same_width_and_height_only_changes_preserve_soft_wraps() {
    let mut parser = vt100::Parser::new(5, 4, 16);
    parser.process(b"abcdef");
    assert!(parser.screen().row_wrapped(0));
    for rows in [5, 8, 5] {
        parser.screen_mut().set_size(rows, 4);
        assert!(parser.screen().row_wrapped(0));
        assert_eq!(parser.screen().contents(), "abcdef");
        assert_eq!(parser.screen().cursor_position(), (1, 2));
    }
    parser.screen_mut().set_size(5, 12);
    assert_eq!(parser.screen().contents(), "abcdef");
    assert_eq!(parser.screen().cursor_position(), (0, 6));
}

#[test]
fn narrow_wide_round_trip_keeps_hard_lines_and_delayed_wrap() {
    let mut parser = vt100::Parser::new(6, 12, 16);
    parser.process(b"abcdefgh\r\nWXYZ");
    parser.screen_mut().set_size(6, 4);
    assert_eq!(parser.screen().contents(), "abcdefgh\nWXYZ");
    assert!(parser.screen().row_wrapped(0));
    assert!(!parser.screen().row_wrapped(1));
    assert_eq!(parser.screen().cursor_position(), (2, 4));
    // A new character after an exactly full logical line must wrap once.
    parser.process(b"!");
    assert_eq!(parser.screen().cursor_position(), (3, 1));
    parser.screen_mut().set_size(6, 12);
    assert_eq!(parser.screen().contents(), "abcdefgh\nWXYZ!");
    assert_eq!(parser.screen().cursor_position(), (1, 5));
}

#[test]
fn odd_width_reflow_keeps_cjk_combining_and_attributes() {
    let mut parser = vt100::Parser::new(8, 12, 32);
    parser.process("\x1b[1;3;4;7;38;2;12;34;56;48;5;42ma界e\u{301}語Z\x1b[0m".as_bytes());
    for cols in [3, 5, 4, 12] {
        parser.screen_mut().set_size(8, cols);
        assert_eq!(parser.screen().contents(), "a界e\u{301}語Z");
        for row in 0..8 {
            for col in 0..cols {
                let cell = parser.screen().cell(row, col).unwrap();
                if cell.has_contents() {
                    assert_eq!(cell.fgcolor(), vt100::Color::Rgb(12, 34, 56));
                    assert_eq!(cell.bgcolor(), vt100::Color::Idx(42));
                    assert!(cell.bold() && cell.italic() && cell.underline() && cell.inverse());
                }
                if cell.is_wide() {
                    assert!(col + 1 < cols);
                    assert!(
                        parser
                            .screen()
                            .cell(row, col + 1)
                            .unwrap()
                            .is_wide_continuation()
                    );
                }
                if cell.is_wide_continuation() {
                    assert!(col > 0);
                    assert_eq!(cell.fgcolor(), vt100::Color::Default);
                    assert_eq!(cell.bgcolor(), vt100::Color::Default);
                    assert!(parser.screen().cell(row, col - 1).unwrap().is_wide());
                }
            }
        }
    }
    assert_eq!(parser.screen().cell(0, 3).unwrap().contents(), "e\u{301}");
    assert_eq!(parser.screen().cursor_position(), (0, 7));
}

#[test]
fn original_wide_character_padding_rejoins_after_resize() {
    let mut parser = vt100::Parser::new(4, 3, 8);
    parser.process("ab界e\u{301}".as_bytes());
    assert!(parser.screen().row_wrapped(0));
    parser.screen_mut().set_size(4, 9);
    assert_eq!(parser.screen().contents(), "ab界e\u{301}");
    assert_eq!(parser.screen().cursor_position(), (0, 5));
}

#[test]
fn reflow_crosses_history_boundary_and_maps_saved_cursor_and_viewport() {
    let mut parser = vt100::Parser::new(3, 4, 8);
    parser.process(b"abcdefghijklmnop");
    assert_eq!(parser.screen().cursor_position(), (2, 4));
    parser.process(b"\x1b7");
    parser.screen_mut().set_scrollback(1);
    assert_eq!(parser.screen().scrollback(), 1);
    parser.screen_mut().set_size(3, 8);
    assert_eq!(parser.screen().scrollback(), 0);
    assert_eq!(parser.screen().contents(), "abcdefghijklmnop");
    assert_eq!(parser.screen().cursor_position(), (1, 8));
    parser.process(b"\x1b[H\x1b8!");
    assert_eq!(parser.screen().cursor_position(), (2, 1));
    assert_eq!(parser.screen().contents(), "abcdefghijklmnop!");
}

#[test]
fn reflow_history_is_bounded_and_keeps_a_scrolled_logical_anchor() {
    let mut parser = vt100::Parser::new(3, 8, 2);
    parser.process(b"111111\r\n222222\r\n333333\r\n444444\r\n555555");
    parser.screen_mut().set_scrollback(1);
    assert!(parser.screen().contents().starts_with("222222"));
    parser.screen_mut().set_size(3, 4);
    assert!(parser.screen().scrollback() <= 2);
    parser.screen_mut().set_scrollback(usize::MAX);
    assert_eq!(parser.screen().scrollback(), 2);
    assert_eq!(parser.screen().contents(), "33\n444444");
    parser.screen_mut().set_scrollback(0);
    assert_eq!(parser.screen().cursor_position(), (2, 2));
    assert_eq!(parser.screen().contents(), "44\n555555");
    parser.process(b"!");
    assert_eq!(parser.screen().contents(), "44\n555555!");
}

#[test]
fn alternate_screen_keeps_physical_rows_while_main_screen_reflows() {
    let mut parser = vt100::Parser::new(6, 4, 8);
    parser.process(b"main-line\x1b[?1049hABCDEFGH");
    assert!(parser.screen().alternate_screen());
    assert!(parser.screen().row_wrapped(0));
    parser.screen_mut().set_size(6, 4);
    assert!(parser.screen().row_wrapped(0));
    parser.screen_mut().set_size(6, 12);
    assert_eq!(parser.screen().contents(), "ABCD\nEFGH");
    assert!(!parser.screen().row_wrapped(0));
    parser.screen_mut().set_scrollback(usize::MAX);
    assert_eq!(parser.screen().scrollback(), 0);
    parser.process(b"\x1b[?1049l");
    assert!(!parser.screen().alternate_screen());
    assert_eq!(parser.screen().contents(), "main-line");
    assert_eq!(parser.screen().cursor_position(), (0, 9));
}

#[test]
fn one_column_resize_physically_clips_existing_cjk_without_panicking() {
    let mut parser = vt100::Parser::new(4, 4, 8);
    parser.process("ab\r\n界Z\r\nlast".as_bytes());
    parser.screen_mut().set_size(4, 1);
    assert_eq!(parser.screen().size(), (4, 1));
    assert_eq!(parser.screen().contents(), "a\n\nl");
    assert_eq!(parser.screen().cursor_position(), (2, 0));
    for row in 0..4 {
        let cell = parser.screen().cell(row, 0).unwrap();
        assert!(!cell.is_wide() && !cell.is_wide_continuation());
    }
    // The resize leaves a usable parser; this does not claim that a new
    // two-cell glyph can be drawn in a one-column grid.
    parser.process(b"!");
    parser.screen_mut().set_size(4, 4);
    assert_eq!(parser.screen().contents(), "a\n\n!");
}

#[test]
fn narrowing_keeps_active_cursor_on_its_cell_and_crops_lower_rows() {
    let mut parser = vt100::Parser::new(3, 4, 8);
    parser.process(b"abcd\r\nEFGH\r\nijkl\x1b[1;1H");
    parser.screen_mut().set_size(3, 2);
    assert_eq!(parser.screen().cursor_position(), (0, 0));
    assert_eq!(parser.screen().contents(), "abcd\nEF");
    assert!(!parser.screen().row_wrapped(2));
    parser.process(b"X");
    assert_eq!(parser.screen().contents(), "Xbcd\nEF");
    assert_eq!(parser.screen().cursor_position(), (0, 1));
    parser.screen_mut().set_scrollback(usize::MAX);
    assert_eq!(parser.screen().scrollback(), 0);
}

#[test]
fn narrowing_maps_saved_cursor_inside_the_retained_cursor_viewport() {
    let mut parser = vt100::Parser::new(3, 4, 8);
    parser.process(b"abcd\r\nEFGH\r\nijkl\x1b[1;2H\x1b7\x1b[1;1H");
    parser.screen_mut().set_size(3, 2);
    parser.process(b"X\x1b[3;1H\x1b8");
    assert_eq!(parser.screen().cursor_position(), (0, 1));
    parser.process(b"Y");
    assert_eq!(parser.screen().contents(), "XYcd\nEF");
    assert_eq!(parser.screen().cursor_position(), (0, 2));
}

#[test]
fn saved_cursor_above_reflow_viewport_restores_at_visible_top_boundary() {
    let mut parser = vt100::Parser::new(3, 4, 8);
    parser.process(b"abcd\r\nEFGH\r\nijkl\x1b[1;1H\x1b7\x1b[3;1H");
    parser.screen_mut().set_size(3, 2);
    // ConPTY keeps the old top at the top and moves down only until the
    // cursor sits on the last row; "kl" below the cursor is cropped.
    assert_eq!(parser.screen().contents(), "EFGH\nij");
    assert_eq!(parser.screen().cursor_position(), (2, 0));
    parser.process(b"\x1b8");
    assert_eq!(parser.screen().cursor_position(), (0, 0));
    parser.process(b"X");
    assert_eq!(parser.screen().cursor_position(), (0, 1));
    assert_eq!(parser.screen().contents(), "XFGH\nij");
    assert_eq!(parser.screen().cell(0, 0).unwrap().contents(), "X");
    assert_eq!(parser.screen().cell(0, 1).unwrap().contents(), "F");
    assert_eq!(parser.screen().cell(2, 0).unwrap().contents(), "i");
}

#[test]
fn saved_cursor_below_cropped_reflow_viewport_restores_at_bottom_boundary() {
    let mut parser = vt100::Parser::new(3, 4, 8);
    parser.process(b"abcd\r\nEFGH\r\nijkl\x1b[3;1H\x1b7\x1b[1;1H");
    parser.screen_mut().set_size(3, 2);
    assert_eq!(parser.screen().contents(), "abcd\nEF");
    assert_eq!(parser.screen().cursor_position(), (0, 0));
    parser.process(b"\x1b8");
    assert_eq!(parser.screen().cursor_position(), (2, 0));
    parser.process(b"X");
    assert_eq!(parser.screen().cursor_position(), (2, 1));
    assert_eq!(parser.screen().contents(), "abcd\nXF");
    assert_eq!(parser.screen().cell(0, 0).unwrap().contents(), "a");
    assert_eq!(parser.screen().cell(2, 0).unwrap().contents(), "X");
    assert_eq!(parser.screen().cell(2, 1).unwrap().contents(), "F");
}

/// Widening after a narrow pane: ConPTY keeps the old top line at the top and
/// leaves blank rows below the cursor. A bottom-anchored viewport made its
/// repaint overwrite the rows at the history seam ("row 3"/"row 4" vanished).
#[test]
fn widening_keeps_the_old_top_line_like_conpty() {
    let mut parser = vt100::Parser::new(4, 4, 100);
    parser.process(b"aaaaaa\r\nbbbbbb\r\n> ");
    // 4 cols: aaaa|aa|bbbb|bb|> ; the screen starts at "aa".
    assert_eq!(parser.screen().contents(), "aa\nbbbbbb\n> ");
    parser.screen_mut().set_size(4, 8);
    // Old top was the first cell of "aa" (column 4 of "aaaaaa"), which now
    // lives on the "aaaaaa" row: that row is the top, the cursor stays inside.
    assert_eq!(parser.screen().contents(), "aaaaaa\nbbbbbb\n> ");
    assert_eq!(parser.screen().cursor_position(), (2, 2));
    parser.screen_mut().set_scrollback(usize::MAX);
    assert_eq!(parser.screen().scrollback(), 0);
}

/// Narrowing pushes rows into history only as far as the cursor needs.
#[test]
fn narrowing_scrolls_only_until_the_cursor_is_on_the_last_row() {
    let mut parser = vt100::Parser::new(4, 8, 100);
    parser.process(b"one\r\ntwotwotwo\r\n> ");
    parser.screen_mut().set_size(4, 4);
    // one|twot|wotw|o|>  -> cursor row 4 must be the last row (index 3).
    assert_eq!(parser.screen().cursor_position(), (3, 2));
    assert_eq!(parser.screen().contents(), "twotwotwo\n> ");
    parser.screen_mut().set_scrollback(1);
    assert_eq!(parser.screen().contents(), "one\ntwotwotwo");
}

/// A height reduction with the cursor near the bottom scrolls the top rows
/// into history, as ConPTY does, instead of cutting the rows the cursor is on.
#[test]
fn height_shrink_scrolls_top_rows_into_history_like_conpty() {
    let mut parser = vt100::Parser::new(6, 10, 100);
    parser.process(b"l1\r\nl2\r\nl3\r\nl4\r\nl5\r\n> ");
    parser.screen_mut().set_size(3, 10);
    assert_eq!(parser.screen().contents(), "l4\nl5\n> ");
    assert_eq!(parser.screen().cursor_position(), (2, 2));
    parser.screen_mut().set_scrollback(3);
    assert_eq!(parser.screen().contents(), "l1\nl2\nl3");
    parser.screen_mut().set_scrollback(0);
    // With room below the cursor, a shrink only drops the empty bottom rows.
    let mut parser = vt100::Parser::new(6, 10, 100);
    parser.process(b"l1\r\n> ");
    parser.screen_mut().set_size(3, 10);
    assert_eq!(parser.screen().contents(), "l1\n> ");
    assert_eq!(parser.screen().cursor_position(), (1, 2));
}

/// The alternate screen keeps physical clipping on a height reduction.
#[test]
fn alternate_screen_height_shrink_still_clips() {
    let mut parser = vt100::Parser::new(4, 10, 100);
    parser.process(b"\x1b[?1049ha\r\nb\r\nc\r\nd");
    parser.screen_mut().set_size(2, 10);
    assert_eq!(parser.screen().contents(), "a\nb");
}

/// Every retained history row followed by the live screen, without reflowing.
fn retained(parser: &mut vt100::Parser) -> (usize, String) {
    parser.screen_mut().set_scrollback(usize::MAX);
    let rows = parser.screen().scrollback();
    let oldest = parser.screen().contents();
    parser.screen_mut().set_scrollback(0);
    (rows, oldest)
}

#[test]
fn wide_wrap_in_a_one_row_pane_keeps_history_and_its_soft_wrap() {
    for (cols, live) in [(2, "c"), (3, "界c")] {
        let mut parser = vt100::Parser::new(1, cols, 16);
        parser.process("ab界c".as_bytes());
        assert_eq!(parser.screen().contents(), live, "cols {cols}");
        assert!(retained(&mut parser).0 > 0, "cols {cols}");
        // The rows that left the screen stay soft wrapped, so widening rejoins them.
        parser.screen_mut().set_size(3, 10);
        assert_eq!(parser.screen().contents(), "ab界c", "cols {cols}");
    }
}

#[test]
fn wide_wrap_in_a_one_row_alternate_screen_leaves_primary_history_alone() {
    let mut parser = vt100::Parser::new(1, 2, 16);
    parser.process(b"hi\r\n");
    parser.process("\x1b[?1049hab界c".as_bytes());
    assert_eq!(parser.screen().contents(), "c");
    parser.process(b"\x1b[?1049l");
    assert_eq!(retained(&mut parser), (1, "hi".to_owned()));
}

#[test]
fn wide_characters_in_a_one_column_pane_are_skipped_without_losing_history() {
    let mut parser = vt100::Parser::new(2, 1, 16);
    parser.process("a\r\nb\r\n界c界d".as_bytes());
    assert_eq!(parser.screen().contents(), "cd");
    assert_eq!(retained(&mut parser), (2, "a\nb".to_owned()));

    let mut parser = vt100::Parser::new(1, 1, 16);
    parser.process("a界b".as_bytes());
    assert_eq!(parser.screen().contents(), "b");
    parser.screen_mut().set_size(3, 10);
    assert_eq!(parser.screen().contents(), "ab");

    // History recorded before a pane was squeezed to one column survives it.
    let mut parser = vt100::Parser::new(2, 6, 16);
    parser.process("中文\r\nkeep\r\n\r\n".as_bytes());
    parser.screen_mut().set_size(2, 1);
    parser.process("界x界y".as_bytes());
    parser.screen_mut().set_size(2, 6);
    let (rows, oldest) = retained(&mut parser);
    assert!(rows >= 2);
    assert!(oldest.starts_with("中文\nkeep"), "{oldest:?}");
}
