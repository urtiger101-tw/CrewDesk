//! Wire tests that need the root crate's `ServerMsg` envelope (`crate::proto`).
//! They stay in the root crate because `crewdesk-proto` cannot see `crate::proto`.

use crewdesk_proto::desktop_protocol::{
    GridClipboard, GridServerMessage, MAX_FRAME_BYTES, fits_frame, write_frame,
};

/// `fits_frame` agrees with `write_frame` byte for byte at the limit, including the
/// `ServerMsg::Grid` envelope the daemon wraps every grid message in.
#[test]
fn fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message() {
    let clipboard = |count: usize| {
        GridServerMessage::Clipboard(GridClipboard {
            pane_id: 1,
            text: "\u{1}".repeat(count),
        })
    };
    let wrapped = |count| crate::proto::ServerMsg::Grid(Box::new(clipboard(count)));
    for count in [10, 174_752, 174_753, 174_754] {
        let size = serde_json::to_vec(&wrapped(count)).unwrap().len();
        for limit in [size as u32 - 1, size as u32] {
            let mut out = Vec::new();
            let written = write_frame(&mut out, &wrapped(count), limit).is_ok();
            assert_eq!(
                fits_frame(&wrapped(count), limit),
                written,
                "{count}@{limit}"
            );
            let cap = limit.min(MAX_FRAME_BYTES) as usize;
            assert_eq!(written, cap >= size, "{count}@{limit}");
        }
    }
    // The review's counterexample: the bare message fits 1 MiB, the wrapped one not.
    assert!(fits_frame(&clipboard(174_754), MAX_FRAME_BYTES));
    assert!(!fits_frame(&wrapped(174_754), MAX_FRAME_BYTES));
    assert!(fits_frame(&wrapped(174_752), MAX_FRAME_BYTES));
}
