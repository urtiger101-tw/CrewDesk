use super::*;
use std::time::{Duration, Instant};

fn url(s: &str) -> ImageLink {
    ImageLink::Url(s.to_string())
}

fn path(s: &str) -> ImageLink {
    ImageLink::Path(s.to_string())
}

#[test]
fn urls_table() {
    let cases: &[(&str, &[&str])] = &[
        ("https://h/a.png", &["https://h/a.png"]),
        ("http://h/a.jpg", &["http://h/a.jpg"]),
        ("see https://h/dir/a.JPEG now", &["https://h/dir/a.JPEG"]),
        ("HTTPS://H/A.PNG", &["HTTPS://H/A.PNG"]),
        ("Http://h/a.Png", &["Http://h/a.Png"]),
        ("https://h/a.png?w=10&h=20", &["https://h/a.png?w=10&h=20"]),
        ("https://h/a.png#frag", &["https://h/a.png"]),
        ("https://h/a.png?x=1#frag", &["https://h/a.png?x=1"]),
        ("https://h:8080/a.png", &["https://h:8080/a.png"]),
        ("https://h/a.png.", &["https://h/a.png"]),
        ("https://h/a.png,", &["https://h/a.png"]),
        ("https://h/a.png;", &["https://h/a.png"]),
        ("https://h/a.png:", &["https://h/a.png"]),
        ("https://h/a.png!", &["https://h/a.png"]),
        ("https://h/a.png?", &["https://h/a.png"]),
        ("'https://h/a.png'", &["https://h/a.png"]),
        ("\"https://h/a.png\"", &["https://h/a.png"]),
        ("`https://h/a.png`", &["https://h/a.png"]),
        ("<https://h/a.png>", &["https://h/a.png"]),
        ("(https://h/a.png)", &["https://h/a.png"]),
        ("(see https://h/a.png).", &["https://h/a.png"]),
        ("[https://h/a.png]", &["https://h/a.png"]),
        ("{https://h/a.png}", &["https://h/a.png"]),
        ("![alt](https://h/a.png)", &["https://h/a.png"]),
        ("[text](https://h/a.png)", &["https://h/a.png"]),
        ("[text](https://h/a.png).", &["https://h/a.png"]),
        ("https://h/a_(b).png", &["https://h/a_(b).png"]),
        ("(https://h/a_(b).png)", &["https://h/a_(b).png"]),
        ("https://h/a%20b.png", &["https://h/a%20b.png"]),
        ("https://h/a.png│", &["https://h/a.png"]),
        ("│ https://h/a.png │", &["https://h/a.png"]),
        ("┃https://h/a.png┃", &["https://h/a.png"]),
        ("圖片https://h/a.png然後", &["https://h/a.png"]),
        ("圖片：https://h/a.png，好", &["https://h/a.png"]),
        ("https://h/a.png。", &["https://h/a.png"]),
        ("https://h/a.png\r", &["https://h/a.png"]),
        (
            "a https://h/a.png https://h/b.jpg",
            &["https://h/a.png", "https://h/b.jpg"],
        ),
    ];
    for (text, want) in cases {
        let got = find_image_links(text);
        let want: Vec<ImageLink> = want.iter().map(|s| url(s)).collect();
        assert_eq!(got, want, "text: {text:?}");
    }
}

#[test]
fn urls_rejected_table() {
    let cases = [
        "https://h/a.png.html",
        "https://h/view?file=a.png",
        "https://h/a.gif",
        "https://h/a.pngx",
        "https://h/.png",
        "https://h/dir/.jpg",
        "https://h/",
        "https://h",
        "https://h.png",
        "https://user@h/a.png",
        "https://user:pw@h/a.png",
        "https:///a.png",
        "ftp://h/a.png",
        "https://h/mypng",
        "https://h/a.png/b",
        "https://",
        "http://",
    ];
    for text in cases {
        let got = find_image_links(text);
        assert!(
            !got.iter().any(|l| matches!(l, ImageLink::Url(_))),
            "text {text:?} gave {got:?}"
        );
    }
}

#[test]
fn url_length_limit() {
    let ok = format!(
        "https://h/{}.png",
        "a".repeat(2048 - "https://h/.png".len())
    );
    assert_eq!(ok.len(), 2048);
    assert_eq!(find_image_links(&ok), vec![url(&ok)]);
    let long = format!("https://h/{}.png", "a".repeat(2049));
    assert!(find_image_links(&long).is_empty());
}

#[test]
fn file_urls() {
    let cases: &[(&str, Option<&str>)] = &[
        ("file:///C:/a/b.png", Some("C:/a/b.png")),
        ("file:///c:/a/b.JPG", Some("c:/a/b.JPG")),
        ("file:///home/u/a.png", Some("/home/u/a.png")),
        ("file://localhost/home/u/a.png", Some("/home/u/a.png")),
        ("FILE:///tmp/a.jpeg", Some("/tmp/a.jpeg")),
        ("file:///tmp/a%20b.png", Some("/tmp/a b.png")),
        ("file:///tmp/%E5%9C%96.png", Some("/tmp/圖.png")),
        ("<file:///tmp/a.png>", Some("/tmp/a.png")),
        ("file:///tmp/a.png.", Some("/tmp/a.png")),
        ("file://server/share/a.png", None),
        ("file://host/tmp/a.png", None),
        ("file:////server/share/a.png", None),
        ("file:///tmp/a.gif", None),
        ("file:///tmp/a%zz.png", None),
        ("file:///tmp/a%ff.png", None),
        ("file:///tmp/a%00.png", None),
        ("file:///tmp/a%7C.png", None),
        ("file:///tmp/.png", None),
        ("file://", None),
    ];
    for (text, want) in cases {
        let got = find_image_links(text);
        match want {
            Some(w) => assert_eq!(got, vec![path(w)], "text: {text:?}"),
            None => assert!(got.is_empty(), "text {text:?} gave {got:?}"),
        }
    }
}

#[test]
fn paths_table() {
    let cases: &[(&str, &[&str])] = &[
        (r"C:\out\a.png", &[r"C:\out\a.png"]),
        ("C:/out/a.png", &["C:/out/a.png"]),
        (r"d:\x\y.JPG", &[r"d:\x\y.JPG"]),
        ("/tmp/a.png", &["/tmp/a.png"]),
        ("~/a.png", &["~/a.png"]),
        (r"~\a.png", &[r"~\a.png"]),
        ("./out/a.png", &["./out/a.png"]),
        (r".\out\a.png", &[r".\out\a.png"]),
        ("../a.png", &["../a.png"]),
        (r"..\a.png", &[r"..\a.png"]),
        ("out/chart.png", &["out/chart.png"]),
        (r"out\chart.png", &[r"out\chart.png"]),
        ("chart.png", &["chart.png"]),
        ("CHART.JPEG", &["CHART.JPEG"]),
        ("saved to /tmp/a.png.", &["/tmp/a.png"]),
        ("saved to /tmp/a.png, then", &["/tmp/a.png"]),
        ("(/tmp/a.png)", &["/tmp/a.png"]),
        ("[/tmp/a.png]", &["/tmp/a.png"]),
        ("![alt](out/a.png)", &["out/a.png"]),
        ("[x](./a.png)", &["./a.png"]),
        ("'/tmp/a.png'", &["/tmp/a.png"]),
        ("\"/tmp/a.png\"", &["/tmp/a.png"]),
        ("`/tmp/a.png`", &["/tmp/a.png"]),
        ("<out/a.png>", &["out/a.png"]),
        ("--out=/tmp/a.png", &["/tmp/a.png"]),
        ("/tmp/a.png:", &["/tmp/a.png"]),
        ("/tmp/圖片.png", &["/tmp/圖片.png"]),
        ("/tmp/a-b_c d.png", &["d.png"]),
        ("│ out/a.png │", &["out/a.png"]),
        ("╭─ out/a.png ─╮", &["out/a.png"]),
        ("圖片：/tmp/a.png，好", &["/tmp/a.png"]),
        ("圖片C:\\x\\a.png", &["C:\\x\\a.png"]),
        ("看~/a.png了", &["~/a.png"]),
        ("🙂 /tmp/a.png 🙂", &["/tmp/a.png"]),
        (
            "/tmp/a.png /tmp/b.jpg ./c.jpeg",
            &["/tmp/a.png", "/tmp/b.jpg", "./c.jpeg"],
        ),
    ];
    for (text, want) in cases {
        let got = find_image_links(text);
        let want: Vec<ImageLink> = want.iter().map(|s| path(s)).collect();
        assert_eq!(got, want, "text: {text:?}");
    }
}

#[test]
fn quoted_paths_with_spaces() {
    let cases: &[(&str, &[&str])] = &[
        (r#""C:\My Files\a b.png""#, &[r"C:\My Files\a b.png"]),
        ("'/tmp/my dir/a b.png'", &["/tmp/my dir/a b.png"]),
        ("`~/my pics/a.jpg`", &["~/my pics/a.jpg"]),
        ("saved 'My Photo.png' ok", &["My Photo.png"]),
        ("it's 'a b.png' and it's fine", &["a b.png"]),
        ("路徑 \"/tmp/我的 圖.png\" 完成", &["/tmp/我的 圖.png"]),
        // The tokens inside a quoted path must not be reported separately.
        (
            "\"/tmp/a b.png\" \"/tmp/c d.png\"",
            &["/tmp/a b.png", "/tmp/c d.png"],
        ),
    ];
    for (text, want) in cases {
        let got = find_image_links(text);
        let want: Vec<ImageLink> = want.iter().map(|s| path(s)).collect();
        assert_eq!(got, want, "text: {text:?}");
    }
    // Unquoted, a path ends at whitespace.
    assert_eq!(find_image_links("/tmp/my dir/a b.png"), vec![path("b.png")]);
    // Padding inside the quotes is not part of a path.
    assert!(find_image_links("\" a b.png\"").len() <= 1);
}

#[test]
fn paths_rejected_table() {
    let cases = [
        r"\\server\share\a.png",
        r"\\?\C:\a.png",
        r"\\.\C:\a.png",
        "//server/share/a.png",
        "mypng",
        "a.pngx",
        "a.png.html",
        ".png",
        "/tmp/.png",
        "./.jpg",
        "...png",
        "a.gif",
        "png",
        "C:a.png",
        "foo:bar/a.png",
        "12:30/a.png",
        "ftp://h/a.png",
    ];
    for text in cases {
        let got = find_image_links(text);
        assert!(got.is_empty(), "text {text:?} gave {got:?}");
    }
}

#[test]
fn path_length_limit() {
    let ok = format!("/{}.png", "a".repeat(1024 - "/.png".len()));
    assert_eq!(ok.len(), 1024);
    assert_eq!(find_image_links(&ok), vec![path(&ok)]);
    let long = format!("/{}.png", "a".repeat(1024));
    assert!(find_image_links(&long).is_empty());
}

#[test]
fn quoted_unc_paths_are_never_reported_whole() {
    for text in [r#""\\server\share\a b.png""#, r#""//server/share/a b.png""#] {
        for link in find_image_links(text) {
            let ImageLink::Path(p) = link else { panic!() };
            assert!(!p.contains("server"), "{text:?} gave {p:?}");
        }
    }
}

#[test]
fn control_characters_split_or_reject() {
    assert_eq!(find_image_links("a\x07b.png"), vec![path("b.png")]);
    for text in [
        "\"/tmp/a<b.png\"",
        "\"/tmp/a|b c.png\"",
        "\"/tmp/a*b c.png\"",
        "\"/tmp/a?b c.png\"",
    ] {
        for link in find_image_links(text) {
            let ImageLink::Path(p) = link else { panic!() };
            assert!(
                !p.contains(['<', '|', '*', '?', '/']),
                "{text:?} gave {p:?}"
            );
        }
    }
}

#[test]
fn no_duplicates_and_order() {
    let text = "/tmp/a.png https://h/b.png /tmp/a.png\nhttps://h/b.png ./c.jpg /tmp/a.png";
    assert_eq!(
        find_image_links(text),
        vec![path("/tmp/a.png"), url("https://h/b.png"), path("./c.jpg")]
    );
    // Order follows the text even when URLs and paths interleave across lines.
    let text = "./one.png\nhttps://h/two.png\n./three.png\nhttps://h/four.png";
    assert_eq!(
        find_image_links(text),
        vec![
            path("./one.png"),
            url("https://h/two.png"),
            path("./three.png"),
            url("https://h/four.png"),
        ]
    );
}

#[test]
fn path_inside_url_is_not_a_path() {
    assert_eq!(
        find_image_links("https://h/a/b.png"),
        vec![url("https://h/a/b.png")]
    );
    // Even when the URL itself is rejected, its parts are not paths.
    assert!(find_image_links("https://u@h/a/b.png").is_empty());
    assert!(find_image_links("https://h/a/b.png.html").is_empty());
    assert!(find_image_links("https://h/v?f=/a/b.png").is_empty());
    assert_eq!(
        find_image_links("https://h/a/b.png /a/b.png"),
        vec![url("https://h/a/b.png"), path("/a/b.png")]
    );
}

#[test]
fn links_at_text_and_line_edges() {
    assert_eq!(find_image_links("/tmp/a.png"), vec![path("/tmp/a.png")]);
    assert_eq!(find_image_links("\n/tmp/a.png\n"), vec![path("/tmp/a.png")]);
    assert_eq!(
        find_image_links("x\r\n/tmp/a.png\r\nhttps://h/b.png"),
        vec![path("/tmp/a.png"), url("https://h/b.png")]
    );
    assert!(find_image_links("").is_empty());
    assert!(find_image_links("\n\n").is_empty());
    assert!(find_image_links("   ").is_empty());
}

#[test]
fn several_links_on_one_line() {
    assert_eq!(
        find_image_links("a.png b.jpg https://h/c.png `d e.png` ~/f.jpeg"),
        vec![
            path("a.png"),
            path("b.jpg"),
            url("https://h/c.png"),
            path("d e.png"),
            path("~/f.jpeg"),
        ]
    );
}

#[test]
fn multibyte_text_does_not_panic() {
    let text = "圖 │ ┌──┐ 🙂🙂 /tmp/日本語.png 한국어 ｆｕｌｌ https://h/é.png ä.png\n\
                ０１２３ https://h/a.png。「~/z.jpg」";
    let got = find_image_links(text);
    assert!(got.contains(&path("/tmp/日本語.png")));
    assert!(got.contains(&url("https://h/a.png")));
    assert!(got.contains(&path("~/z.jpg")));
    // Every char boundary prefix/suffix of a multibyte string is safe.
    let s = "見https://h/圖.png『/tmp/圖 a.png』\"圖 b.png\"";
    for (i, _) in s.char_indices() {
        let _ = find_image_links(&s[i..]);
        let _ = find_image_links(&s[..i]);
    }
}

fn assert_fast(text: &str) {
    let start = Instant::now();
    let _ = find_image_links(text);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "took {:?}",
        start.elapsed()
    );
}

#[test]
fn garbage_is_fast() {
    assert_fast(&"a.png".repeat(40_000));
    assert_fast(&"/".repeat(200_000));
    assert_fast(&"\\".repeat(200_000));
    assert_fast(&"https://".repeat(25_000));
    assert_fast(&"(".repeat(200_000));
    assert_fast(&")".repeat(200_000));
    assert_fast(&"\"".repeat(200_000));
    assert_fast(&"'a ".repeat(70_000));
    assert_fast(&"`x y.png ".repeat(25_000));
    assert_fast(&"https://h/a.png?".repeat(13_000));
    assert_fast(&"https://h/a.png.".repeat(13_000));
    assert_fast(&"圖".repeat(70_000));
    assert_fast(&"a\n".repeat(100_000));
    assert_fast(&"/a.png ".repeat(30_000));
    assert_fast(&format!("https://h/{}", ")".repeat(200_000)));
}

#[test]
fn many_links_are_found_in_order() {
    let text: String = (0..2000).map(|i| format!("/tmp/{i}.png\n")).collect();
    let got = find_image_links(&text);
    assert_eq!(got.len(), 2000);
    assert_eq!(got[0], path("/tmp/0.png"));
    assert_eq!(got[1999], path("/tmp/1999.png"));
}

#[test]
fn resolve_absolute_and_relative() {
    let cwd = Path::new(if cfg!(windows) { r"C:\work" } else { "/work" });
    if cfg!(windows) {
        assert_eq!(
            resolve_local(r"C:\out\a.png", Some(cwd)),
            Some(PathBuf::from(r"C:\out\a.png"))
        );
        assert_eq!(
            resolve_local("C:/out/a.png", None),
            Some(PathBuf::from("C:/out/a.png"))
        );
        assert_eq!(
            resolve_local("/tmp/a.png", Some(cwd)),
            Some(PathBuf::from("/tmp/a.png"))
        );
    } else {
        assert_eq!(
            resolve_local("/tmp/a.png", Some(cwd)),
            Some(PathBuf::from("/tmp/a.png"))
        );
    }
    assert_eq!(
        resolve_local("out/a.png", Some(cwd)),
        Some(cwd.join("out/a.png"))
    );
    assert_eq!(
        resolve_local("./a.png", Some(cwd)),
        Some(cwd.join("./a.png"))
    );
    assert_eq!(
        resolve_local("../a.png", Some(cwd)),
        Some(cwd.join("../a.png"))
    );
    assert_eq!(resolve_local("a.png", Some(cwd)), Some(cwd.join("a.png")));
    assert_eq!(resolve_local("a.png", None), None);
    assert_eq!(resolve_local("out/a.png", None), None);
}

#[test]
fn resolve_home() {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    assert_eq!(resolve_local("~/a.png", None), Some(home.join("a.png")));
    assert_eq!(resolve_local(r"~\a.png", None), Some(home.join("a.png")));
    assert_eq!(
        resolve_local("~/pics/a.png", Some(Path::new("/x"))),
        Some(home.join("pics/a.png"))
    );
}

#[test]
fn resolve_rejects_unsafe_input() {
    let cwd = Some(Path::new("/work"));
    for p in [
        "",
        r"\\server\share\a.png",
        r"\\?\C:\a.png",
        r"\\.\C:\a.png",
        "//server/share/a.png",
        "C:a.png",
    ] {
        assert_eq!(resolve_local(p, cwd), None, "path {p:?}");
    }
}
