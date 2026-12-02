//! Find image links (http(s) URLs and local file paths) in pane output text.
//!
//! Pure and linear-time: no file system, no network. The text is untrusted terminal output.
use std::path::{Path, PathBuf};

const MAX_URL_BYTES: usize = 2048;
const MAX_PATH_BYTES: usize = 1024;

/// One image link found in pane text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageLink {
    /// An `http://` or `https://` URL whose path ends in a supported image extension.
    Url(String),
    /// A local file path (absolute, `~/`, relative, or taken from a `file://` URL), as written.
    Path(String),
}

/// Image links in `text`, in order of appearance, without duplicates.
pub fn find_image_links(text: &str) -> Vec<ImageLink> {
    let mut found: Vec<(usize, ImageLink)> = Vec::new();
    let mut base = 0usize;
    for line in text.split('\n') {
        scan_line(line, base, &mut found);
        base += line.len() + 1;
    }
    found.sort_by_key(|(pos, _)| *pos);
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter_map(|(_, link)| seen.insert(link.clone()).then_some(link))
        .collect()
}

fn scan_line(line: &str, base: usize, out: &mut Vec<(usize, ImageLink)>) {
    let urls = scan_urls(line, base, out);
    let mut covered = urls.clone();
    scan_quoted(line, base, &urls, &mut covered, out);
    covered.sort_unstable();
    let covered = merge_ranges(covered);
    scan_tokens(line, base, &covered, out);
}

fn merge_ranges(sorted: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(sorted.len());
    for (s, e) in sorted {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

fn in_ranges(ranges: &[(usize, usize)], pos: usize) -> bool {
    let idx = ranges.partition_point(|&(_, end)| end <= pos);
    ranges.get(idx).is_some_and(|&(start, _)| start <= pos)
}

// ---------------------------------------------------------------------------------------------
// URLs

fn scheme_at(b: &[u8], i: usize) -> Option<usize> {
    for scheme in [&b"https://"[..], b"http://", b"file://"] {
        if b.get(i..i + scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
        {
            return Some(scheme.len());
        }
    }
    None
}

fn is_url_byte(c: u8) -> bool {
    c.is_ascii_graphic() && !matches!(c, b'<' | b'>' | b'"' | b'`' | b'|' | b'\\' | b'^')
}

/// Scans scheme candidates; returns their (line-relative) ranges, accepted or not.
fn scan_urls(line: &str, base: usize, out: &mut Vec<(usize, ImageLink)>) -> Vec<(usize, usize)> {
    let b = line.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if matches!(b[i], b'h' | b'H' | b'f' | b'F')
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && let Some(scheme_len) = scheme_at(b, i)
        {
            let mut j = i + scheme_len;
            while j < b.len() && is_url_byte(b[j]) {
                j += 1;
            }
            ranges.push((i, j));
            if let Some(link) = url_candidate(&line[i..j]) {
                out.push((base + i, link));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    ranges
}

fn url_candidate(raw: &str) -> Option<ImageLink> {
    let scheme_len = scheme_at(raw.as_bytes(), 0)?;
    let is_file = raw.as_bytes()[0].eq_ignore_ascii_case(&b'f');
    let mut s = trim_trailing(raw);
    if let Some(p) = s.find('#') {
        s = trim_trailing(&s[..p]);
    }
    if s.len() > MAX_URL_BYTES || s.len() <= scheme_len {
        return None;
    }
    let rest = &s[scheme_len..];
    let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (auth, tail) = rest.split_at(auth_end);
    let path_part = tail.split('?').next().unwrap_or("");
    if !path_part.starts_with('/') || !has_image_ext(path_part) {
        return None;
    }
    if is_file {
        if !(auth.is_empty() || auth.eq_ignore_ascii_case("localhost")) {
            return None;
        }
        let decoded = percent_decode(path_part)?;
        let b = decoded.as_bytes();
        let local = if b.len() >= 4
            && b[0] == b'/'
            && b[1].is_ascii_alphabetic()
            && b[2] == b':'
            && matches!(b[3], b'/' | b'\\')
        {
            &decoded[1..]
        } else {
            decoded.as_str()
        };
        if !valid_path(local) || !has_image_ext(local) {
            return None;
        }
        return Some(ImageLink::Path(local.to_string()));
    }
    if auth.is_empty() || auth.contains('@') {
        return None;
    }
    Some(ImageLink::Url(s.to_string()))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------------------------------------
// Shared helpers

fn ends_ci(b: &[u8], suffix: &[u8]) -> bool {
    b.len() >= suffix.len() && b[b.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// True when `s` ends in `.png`/`.jpg`/`.jpeg` after a non-empty file name stem.
fn has_image_ext(s: &str) -> bool {
    let b = s.as_bytes();
    let ext_len = if ends_ci(b, b".png") || ends_ci(b, b".jpg") {
        4
    } else if ends_ci(b, b".jpeg") {
        5
    } else {
        return false;
    };
    let stem = &b[..b.len() - ext_len];
    let name_start = stem
        .iter()
        .rposition(|&c| c == b'/' || c == b'\\')
        .map_or(0, |p| p + 1);
    stem[name_start..].iter().any(|&c| c != b'.')
}

/// Strips trailing sentence/markup punctuation and unbalanced closing brackets.
fn trim_trailing(s: &str) -> &str {
    let (mut paren, mut square, mut curly, mut angle) = (0i64, 0i64, 0i64, 0i64);
    for c in s.bytes() {
        match c {
            b'(' => paren += 1,
            b')' => paren -= 1,
            b'[' => square += 1,
            b']' => square -= 1,
            b'{' => curly += 1,
            b'}' => curly -= 1,
            b'<' => angle += 1,
            b'>' => angle -= 1,
            _ => {}
        }
    }
    let mut end = s.len();
    while end > 0 {
        let last = s.as_bytes()[end - 1];
        let pop = match last {
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b'\'' | b'"' => true,
            b')' if paren < 0 => {
                paren += 1;
                true
            }
            b']' if square < 0 => {
                square += 1;
                true
            }
            b'}' if curly < 0 => {
                curly += 1;
                true
            }
            b'>' if angle < 0 => {
                angle += 1;
                true
            }
            _ => false,
        };
        if !pop {
            break;
        }
        end -= 1;
    }
    &s[..end]
}

/// Structural checks shared by every local path candidate.
fn valid_path(p: &str) -> bool {
    if p.is_empty() || p.len() > MAX_PATH_BYTES {
        return false;
    }
    if p.starts_with("\\\\") || p.starts_with("//") {
        return false; // UNC and device paths would contact a remote server
    }
    let b = p.as_bytes();
    for (i, c) in p.char_indices() {
        if c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*') {
            return false;
        }
        if c == ':' {
            let drive =
                i == 1 && b[0].is_ascii_alphabetic() && matches!(b.get(2), Some(b'/' | b'\\'));
            if !drive {
                return false;
            }
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Quoted paths (may contain spaces)

fn scan_quoted(
    line: &str,
    base: usize,
    urls: &[(usize, usize)],
    covered: &mut Vec<(usize, usize)>,
    out: &mut Vec<(usize, ImageLink)>,
) {
    let b = line.as_bytes();
    for q in [b'"', b'\'', b'`'] {
        let mut i = 0;
        while i < b.len() {
            let opening = b[i] == q
                && (q != b'\'' || i == 0 || !b[i - 1].is_ascii_alphanumeric())
                && !in_ranges(urls, i);
            if !opening {
                i += 1;
                continue;
            }
            let Some(rel) = b[i + 1..].iter().position(|&c| c == q) else {
                break; // no closing quote of this kind anywhere after
            };
            let close = i + 1 + rel;
            let content = &line[i + 1..close];
            if content.contains([' ', '\t'])
                && !content.starts_with([' ', '\t'])
                && !content.ends_with([' ', '\t'])
                && !content.contains("://")
                && valid_path(content)
                && has_image_ext(content)
            {
                out.push((base + i + 1, ImageLink::Path(content.to_string())));
                covered.push((i, close + 1));
            }
            i = close + 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Unquoted path tokens

fn is_path_delim(c: char) -> bool {
    if c.is_whitespace() || c.is_control() {
        return true;
    }
    if matches!(
        c,
        '"' | '\''
            | '`'
            | '<'
            | '>'
            | '|'
            | '*'
            | '?'
            | ','
            | ';'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '='
    ) {
        return true;
    }
    matches!(
        c as u32,
        0x2000..=0x206F   // general punctuation (quotes, bullets, ellipsis)
        | 0x2190..=0x2BFF // arrows, box drawing, blocks, shapes, symbols
        | 0x3000..=0x303F // CJK punctuation
        | 0xE000..=0xF8FF // private use (icon fonts)
        | 0xFF00..=0xFFEF // fullwidth forms
        | 0x1F000..=0x1FAFF // emoji
    )
}

fn scan_tokens(
    line: &str,
    base: usize,
    covered: &[(usize, usize)],
    out: &mut Vec<(usize, ImageLink)>,
) {
    let mut start: Option<usize> = None;
    let mut ci = 0;
    let mut i = 0;
    while i < line.len() {
        while ci < covered.len() && covered[ci].1 <= i {
            ci += 1;
        }
        if ci < covered.len() && covered[ci].0 == i {
            if let Some(s) = start.take() {
                emit_token(&line[s..i], base + s, out);
            }
            i = covered[ci].1;
            continue;
        }
        let Some(c) = line[i..].chars().next() else {
            break;
        };
        if is_path_delim(c) {
            if let Some(s) = start.take() {
                emit_token(&line[s..i], base + s, out);
            }
        } else if start.is_none() {
            start = Some(i);
        }
        i += c.len_utf8();
    }
    if let Some(s) = start {
        emit_token(&line[s..], base + s, out);
    }
}

/// Offset in `tok` of the first path anchor (drive, `~/`, `./`, `../`) glued to a preceding
/// non-ASCII character such as CJK text; 0 when there is none.
fn anchor_offset(tok: &str) -> usize {
    for (idx, c) in tok.char_indices() {
        if c.is_ascii() {
            continue;
        }
        let at = idx + c.len_utf8();
        let rest = tok.as_bytes().get(at..).unwrap_or_default();
        let sep = |x: Option<&u8>| matches!(x, Some(b'/' | b'\\'));
        let anchored = (rest.first().is_some_and(u8::is_ascii_alphabetic)
            && rest.get(1) == Some(&b':')
            && sep(rest.get(2)))
            || (rest.first() == Some(&b'~') && sep(rest.get(1)))
            || (rest.first() == Some(&b'.') && sep(rest.get(1)))
            || (rest.starts_with(b"..") && sep(rest.get(2)));
        if anchored {
            return at;
        }
    }
    0
}

fn emit_token(tok: &str, pos: usize, out: &mut Vec<(usize, ImageLink)>) {
    let off = anchor_offset(tok);
    let mut tok = &tok[off..];
    if !has_image_ext(tok) {
        // Text glued right after the extension (`a.png了`): cut at the first non-ASCII
        // character that follows an image extension.
        if let Some(cut) = tok
            .char_indices()
            .find(|&(i, c)| !c.is_ascii() && has_image_ext(&tok[..i]))
            .map(|(i, _)| i)
        {
            tok = &tok[..cut];
        }
    }
    let tok = trim_trailing(tok);
    if tok.len() > MAX_PATH_BYTES || !has_image_ext(tok) || !valid_path(tok) {
        return;
    }
    out.push((pos + off, ImageLink::Path(tok.to_string())));
}

// ---------------------------------------------------------------------------------------------
// Resolution

/// The absolute path a `ImageLink::Path` value names: absolute paths as they are, `~/` under the
/// home directory, anything else joined to `cwd`. `None` when it cannot be resolved.
pub fn resolve_local(path: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if path.is_empty() || path.starts_with("\\\\") || path.starts_with("//") {
        return None;
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        let home = dirs::home_dir()?;
        return Some(home.join(rest));
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return Some(p.to_path_buf());
    }
    if cfg!(windows) && path.starts_with(['/', '\\']) {
        return Some(p.to_path_buf());
    }
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return None; // drive-relative (`C:a.png`) is not a stable location
    }
    Some(cwd?.join(p))
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
