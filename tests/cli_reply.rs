//! A one-shot command must not exit 0 when the hub's reply is missing or cut off. The hub here
//! is a fixture on a private socket; no daemon is started or contacted.
mod common;
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, prelude::*,
};
use std::io::{Read, Write};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `ls` against a hub that reads the request, writes `reply` and closes.
fn ls(reply: Vec<u8>) -> Output {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let file = format!(
        "crewdesk-reply-test-{}-{}.sock",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let name = if GenericNamespaced::is_supported() {
        file.clone().to_ns_name::<GenericNamespaced>().unwrap()
    } else {
        std::env::temp_dir()
            .join(&file)
            .to_fs_name::<GenericFilePath>()
            .unwrap()
    };
    let listener = ListenerOptions::new().name(name).create_sync().unwrap();
    let hub = std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap();
        let mut length = [0; 4];
        stream.read_exact(&mut length).unwrap();
        let mut request = vec![0; u32::from_le_bytes(length) as usize];
        stream.read_exact(&mut request).unwrap();
        stream.write_all(&reply).unwrap();
        // The client may already have given up on a cut frame.
        let _ = stream.flush();
    });
    let root = std::env::temp_dir().join(file.trim_end_matches(".sock"));
    let output = common::command(&root)
        .env("CREWDESK_SOCKET", &file)
        .env("CREWDESK_LANG", "en")
        .arg("ls")
        .output()
        .unwrap();
    hub.join().unwrap();
    output
}

fn frame(json: &str) -> Vec<u8> {
    let mut frame = (json.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(json.as_bytes());
    frame
}

#[test]
fn a_whole_reply_without_any_end_marker_is_success() {
    // What every hub so far sends: one frame, then it closes the connection.
    let output = ls(frame(r#"{"Text":"work: 1 windows\n"}"#));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "work: 1 windows\n");
}

#[test]
fn a_missing_or_cut_off_reply_is_a_failure() {
    let whole = frame(r#"{"Text":"work: 1 windows\n"}"#);
    let mut then_cut = whole.clone();
    then_cut.extend_from_slice(&whole[..7]);
    for (case, reply) in [
        ("closed without a reply", Vec::new()),
        ("cut inside the length", whole[..2].to_vec()),
        ("cut inside the body", whole[..whole.len() - 3].to_vec()),
        ("cut after a whole frame", then_cut),
    ] {
        let output = ls(reply);
        assert_eq!(output.status.code(), Some(1), "{case}: {output:?}");
        assert!(!output.stderr.is_empty(), "{case}");
    }
}
