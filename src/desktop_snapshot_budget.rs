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
