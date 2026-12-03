use super::*;
use std::io::Write;
use std::net::TcpListener;

fn tiny_png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[255u8; 16]).unwrap();
    }
    out
}

/// A body that starts with the JPEG magic (the downloader only sniffs the magic).
fn fake_jpeg() -> Vec<u8> {
    let mut v = vec![0xff, 0xd8, 0xff, 0xe0];
    v.extend_from_slice(&[7u8; 64]);
    v
}

fn response(status: &str, extra: &[&str], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\n").into_bytes();
    for h in extra {
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
    out.extend_from_slice(body);
    out
}

fn redirect(to: &str) -> Vec<u8> {
    response("302 Found", &[&format!("Location: {to}")], b"")
}

/// Serve `handler(path, port)` -> raw response bytes on 127.0.0.1:0. Returns the port.
fn serve<F>(handler: F) -> u16
where
    F: Fn(&str, u16) -> Vec<u8> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match std::io::Read::read(&mut stream, &mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let text = String::from_utf8_lossy(&buf).into_owned();
            let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
            let _ = stream.write_all(&handler(&path, port));
            let _ = stream.flush();
        }
    });
    port
}

fn loopback_policy() -> Policy {
    Policy {
        allow_loopback: true,
        max_bytes: 1024 * 1024,
        max_redirects: 3,
        total_timeout: Duration::from_secs(10),
    }
}

#[test]
fn classifier_rejects_non_global_v4() {
    for s in [
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "127.9.9.9",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.0.0.8",
        "192.0.2.1",
        "192.168.1.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.7",
        "203.0.113.9",
        "224.0.0.1",
        "239.255.255.255",
        "240.0.0.1",
        "255.255.255.255",
    ] {
        assert!(!is_global_ip(s.parse().unwrap()), "{s} must be refused");
    }
}

#[test]
fn classifier_accepts_global_v4() {
    for s in [
        "1.1.1.1",
        "8.8.8.8",
        "100.63.255.255",
        "100.128.0.1",
        "172.15.0.1",
        "172.32.0.1",
        "198.17.0.1",
        "198.20.0.1",
        "203.0.114.1",
        "223.255.255.255",
    ] {
        assert!(is_global_ip(s.parse().unwrap()), "{s} must be allowed");
    }
}

#[test]
fn classifier_rejects_non_global_v6() {
    for s in [
        "::",
        "::1",
        "fe80::1",
        "febf::1",
        "fc00::1",
        "fd12:3456::1",
        "ff02::1",
        "2001:db8::1",
        "2001::1",
        "2001:2::1",
        "2001:10::1",
        "3fff::1",
        "64:ff9b::808:808",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "::ffff:192.168.0.1",
        "::ffff:0.0.0.0",
        "::127.0.0.1",
        "::10.0.0.1",
        "::8.8.8.8",
        "2002:7f00:1::1",
        "2002:0a00:1::1",
        "2002:c0a8:101::",
    ] {
        assert!(!is_global_ip(s.parse().unwrap()), "{s} must be refused");
    }
}

#[test]
fn classifier_accepts_global_v6() {
    for s in [
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
        "2a00:1450:4001::1",
        "::ffff:8.8.8.8",
        "2002:0808:0808::1",
    ] {
        assert!(is_global_ip(s.parse().unwrap()), "{s} must be allowed");
    }
}

#[test]
fn loopback_policy_only_widens_to_loopback() {
    let p = loopback_policy();
    assert!(ip_allowed("127.0.0.1".parse().unwrap(), &p));
    assert!(ip_allowed("::1".parse().unwrap(), &p));
    assert!(!ip_allowed("10.0.0.1".parse().unwrap(), &p));
    assert!(!ip_allowed("169.254.169.254".parse().unwrap(), &p));
    assert!(!ip_allowed("127.0.0.1".parse().unwrap(), &Policy::STRICT));
}

#[test]
fn strict_policy_rejects_blocked_targets() {
    for url in [
        "http://127.0.0.1:9/a.png",
        "http://localhost:9/a.png",
        "http://[::1]/a.png",
        "http://[::ffff:127.0.0.1]/a.png",
        "http://10.0.0.1/a.png",
        "http://192.168.1.1/a.png",
        "http://169.254.169.254/latest/meta-data",
        "http://100.64.0.1/a.png",
        "http://0.0.0.0/a.png",
        "https://[fe80::1]/a.png",
    ] {
        let err = fetch_image(url).unwrap_err();
        assert_eq!(err, "address not allowed", "{url}");
    }
}

#[test]
fn strict_policy_never_reaches_a_local_listener() {
    let hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = hit.clone();
    let png = tiny_png();
    let port = serve(move |_, _| {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        response("200 OK", &[], &png)
    });
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        let err = fetch_image(&format!("http://{host}:{port}/a.png")).unwrap_err();
        assert!(
            err == "address not allowed" || err == "host not found",
            "{host}: {err}"
        );
    }
    assert!(!hit.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn lying_content_length_cannot_exceed_the_limit() {
    let mut big = tiny_png();
    big.extend(std::iter::repeat_n(0u8, 5000));
    let policy = Policy {
        max_bytes: 1000,
        ..loopback_policy()
    };
    // Declares a small body, sends far more.
    let port = serve(move |_, _| {
        let mut out =
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 50\r\n\r\n".to_vec();
        out.extend_from_slice(&big);
        out
    });
    let got = fetch_with(&format!("http://127.0.0.1:{port}/a.png"), &policy);
    match got {
        Ok(bytes) => assert!(bytes.len() <= 1000, "got {} bytes", bytes.len()),
        Err(e) => assert!(!e.is_empty()),
    }
}

#[test]
fn slow_body_hits_the_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                let _ = std::io::Read::read(&mut stream, &mut buf);
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n\x89PNG\r\n\x1a\n");
                for _ in 0..200 {
                    std::thread::sleep(Duration::from_millis(50));
                    if stream.write_all(b"x").is_err() {
                        break;
                    }
                }
            });
        }
    });
    let policy = Policy {
        total_timeout: Duration::from_millis(600),
        ..loopback_policy()
    };
    let start = Instant::now();
    let err = fetch_with(&format!("http://127.0.0.1:{port}/a.png"), &policy).unwrap_err();
    assert_eq!(err, "timed out");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn stalled_body_times_out_before_the_peer_closes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (started, body_started) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        assert_ne!(stream.read(&mut buf).unwrap(), 0);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n\x89PNG\r\n\x1a\n")
            .unwrap();
        started.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(4)).is_ok()
    });

    let policy = Policy {
        total_timeout: Duration::from_millis(600),
        ..loopback_policy()
    };
    let start = Instant::now();
    let got = fetch_with(&format!("http://127.0.0.1:{port}/a.png"), &policy);
    let elapsed = start.elapsed();
    body_started
        .try_recv()
        .expect("peer sent headers and a partial body");
    let _ = release.send(());
    assert!(
        server.join().unwrap(),
        "client returned after the stall ended"
    );
    assert_eq!(got.unwrap_err(), "timed out");
    assert!(
        elapsed >= policy.total_timeout / 2 && elapsed < Duration::from_secs(3),
        "{elapsed:?}"
    );
}

#[test]
fn prematurely_closed_body_is_a_read_failure() {
    let port = serve(|_, _| {
        b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 100\r\n\r\n\x89PNG\r\n\x1a\n"
            .to_vec()
    });
    let err = fetch_with(
        &format!("http://127.0.0.1:{port}/a.png"),
        &loopback_policy(),
    )
    .unwrap_err();
    assert_eq!(err, "read failed");
}

#[test]
fn https_to_http_redirect_is_refused() {
    // Exercised on the pure redirect decision: a hop from https to http never connects.
    let from: Uri = "https://example.com/a".parse().unwrap();
    let next = parse_url(&join_location(&from, "http://example.com/b.png").unwrap()).unwrap();
    assert_eq!(
        check_hop(&from, &next).unwrap_err(),
        "redirect downgrades https to http"
    );
    assert!(check_hop(&next, &from).is_ok());
}

#[test]
fn proxy_environment_is_ignored() {
    let agent_config = Agent::config_builder().proxy(None).build();
    assert!(agent_config.proxy().is_none());
}

#[test]
fn rejects_userinfo_and_bad_schemes() {
    for url in [
        "http://user:pass@example.com/a.png",
        "https://user@example.com/a.png",
        "ftp://example.com/a.png",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "gopher://example.com/",
        "//example.com/a.png",
        "/a.png",
        "not a url",
        "",
        "http://",
    ] {
        assert!(fetch_image(url).is_err(), "{url} must be rejected");
    }
    assert_eq!(
        fetch_image("http://u:p@example.com/").unwrap_err(),
        "url credentials not allowed"
    );
}

#[test]
fn downloads_png() {
    let png = tiny_png();
    let body = png.clone();
    let port = serve(move |_, _| response("200 OK", &["Content-Type: image/png"], &body));
    let got = fetch_with(
        &format!("http://127.0.0.1:{port}/a.png"),
        &loopback_policy(),
    )
    .unwrap();
    assert_eq!(got, png);
}

#[test]
fn downloads_jpeg_without_content_type() {
    let jpg = fake_jpeg();
    let body = jpg.clone();
    let port = serve(move |_, _| response("200 OK", &[], &body));
    let got = fetch_with(&format!("http://127.0.0.1:{port}/a"), &loopback_policy()).unwrap();
    assert_eq!(got, jpg);
}

#[test]
fn rejects_non_image_body() {
    let port = serve(|_, _| response("200 OK", &["Content-Type: image/png"], b"<html>hi</html>"));
    let err = fetch_with(
        &format!("http://127.0.0.1:{port}/a.png"),
        &loopback_policy(),
    )
    .unwrap_err();
    assert!(err.contains("not a PNG or JPEG"), "{err}");
    assert!(!err.contains("html"), "{err}");
}

#[test]
fn rejects_404() {
    let port = serve(|_, _| response("404 Not Found", &[], b"secret body text"));
    let err = fetch_with(
        &format!("http://127.0.0.1:{port}/a.png"),
        &loopback_policy(),
    )
    .unwrap_err();
    assert_eq!(err, "http status 404");
}

#[test]
fn rejects_oversize_by_content_length_and_by_streaming() {
    let mut big = tiny_png();
    big.extend(std::iter::repeat_n(0u8, 5000));
    let policy = Policy {
        max_bytes: 1000,
        ..loopback_policy()
    };
    // Declared length over the limit: rejected up front.
    let body = big.clone();
    let port = serve(move |_, _| response("200 OK", &[], &body));
    let err = fetch_with(&format!("http://127.0.0.1:{port}/a.png"), &policy).unwrap_err();
    assert_eq!(err, "response too large");

    // No Content-Length (close-delimited): rejected while streaming.
    let body = big;
    let port = serve(move |_, _| {
        let mut out = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        out.extend_from_slice(&body);
        out
    });
    let err = fetch_with(&format!("http://127.0.0.1:{port}/a.png"), &policy).unwrap_err();
    assert_eq!(err, "response too large");
}

#[test]
fn follows_redirects_including_relative() {
    let png = tiny_png();
    let body = png.clone();
    let port = serve(move |path, port| match path {
        "/start" => redirect(&format!("http://127.0.0.1:{port}/second")),
        "/second" => redirect("/dir/third"),
        "/dir/third" => redirect("final.png"),
        "/dir/final.png" => response("200 OK", &[], &body),
        _ => response("404 Not Found", &[], b""),
    });
    let got = fetch_with(
        &format!("http://127.0.0.1:{port}/start"),
        &loopback_policy(),
    )
    .unwrap();
    assert_eq!(got, png);
}

#[test]
fn rejects_too_many_redirects() {
    let port = serve(|_, _| redirect("/again"));
    let err = fetch_with(
        &format!("http://127.0.0.1:{port}/start"),
        &loopback_policy(),
    )
    .unwrap_err();
    assert_eq!(err, "too many redirects");
}

#[test]
fn exactly_max_redirects_is_allowed() {
    let png = tiny_png();
    let body = png.clone();
    let port = serve(move |path, _| match path {
        "/0" => redirect("/1"),
        "/1" => redirect("/2"),
        "/2" => redirect("/3"),
        "/3" => response("200 OK", &[], &body),
        _ => response("404 Not Found", &[], b""),
    });
    let got = fetch_with(&format!("http://127.0.0.1:{port}/0"), &loopback_policy()).unwrap();
    assert_eq!(got, png);
}

#[test]
fn rejects_redirect_to_blocked_address() {
    for target in [
        "http://10.0.0.1/a.png",
        "http://169.254.169.254/latest/meta-data/",
        "//192.168.0.1/a.png",
    ] {
        let target = target.to_string();
        let port = serve(move |_, _| redirect(&target));
        // Loopback is allowed for the first hop only; the redirect target is private.
        let err = fetch_with(
            &format!("http://127.0.0.1:{port}/start"),
            &loopback_policy(),
        )
        .unwrap_err();
        assert_eq!(err, "address not allowed");
    }
}

#[test]
fn rejects_redirect_with_userinfo_or_bad_scheme() {
    for target in [
        "http://u:p@127.0.0.1/a.png",
        "ftp://127.0.0.1/a.png",
        "file:///x",
    ] {
        let target = target.to_string();
        let port = serve(move |_, _| redirect(&target));
        assert!(fetch_with(&format!("http://127.0.0.1:{port}/s"), &loopback_policy()).is_err());
    }
}

#[test]
fn redirect_without_location_is_error() {
    let port = serve(|_, _| response("302 Found", &[], b""));
    let err = fetch_with(&format!("http://127.0.0.1:{port}/s"), &loopback_policy()).unwrap_err();
    assert_eq!(err, "redirect without location");
}

#[test]
fn join_location_forms() {
    let base: Uri = "https://example.com:8443/a/b/c.png?x=1".parse().unwrap();
    assert_eq!(
        join_location(&base, "https://other.org/z").unwrap(),
        "https://other.org/z"
    );
    assert_eq!(
        join_location(&base, "//other.org/z").unwrap(),
        "https://other.org/z"
    );
    assert_eq!(
        join_location(&base, "/z.png").unwrap(),
        "https://example.com:8443/z.png"
    );
    assert_eq!(
        join_location(&base, "d.png").unwrap(),
        "https://example.com:8443/a/b/d.png"
    );
    assert_eq!(
        join_location(&base, "?y=2").unwrap(),
        "https://example.com:8443/a/b/c.png?y=2"
    );
    assert!(join_location(&base, "  ").is_err());
}

/// Live check of the real TLS path (rustls + bundled roots). Needs the internet, so it only
/// runs on request: `cargo test --lib live_https_fetch -- --ignored`.
#[test]
#[ignore = "needs internet access"]
fn live_https_fetch_returns_a_png() {
    let bytes = fetch_image(
        "https://www.google.com/images/branding/googlelogo/1x/googlelogo_color_272x92dp.png",
    )
    .expect("download");
    assert!(bytes.starts_with(PNG_MAGIC));
    let prepared =
        crate::image_preview::prepare_preview_bytes("live", &bytes, None, 1024).expect("prepare");
    assert_eq!((prepared.width, prepared.height), (272, 92));
}
