use unicode_segmentation::UnicodeSegmentation;

pub const GENERIC_TITLE: &str = "Conversation / 對話";

/// Conservative screening, not a guarantee that arbitrary text contains no secret.
pub fn safe_title(raw: Option<&str>, privacy: bool) -> String {
    let Some(raw) = raw.filter(|s| !privacy && !s.is_empty() && s.len() <= 4096) else {
        return GENERIC_TITLE.into();
    };
    if raw.chars().any(|c| (c.is_control() && !matches!(c, '\n' | '\r' | '\t')) || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) { return GENERIC_TITLE.into(); }
    let lower = raw.to_ascii_lowercase();
    // Reject uncertain credentials and structured content instead of exposing a partial secret.
    if [
        "bearer",
        "password",
        "passwd",
        "secret",
        "api_key",
        "api-key",
        "apikey",
        "authorization",
        "token",
        "private key",
        "://",
        "{",
        "}",
        "[",
        "]",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return GENERIC_TITLE.into();
    }
    if raw.split_whitespace().any(|word| {
        let known_format = word
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .any(|part| {
                let part = part.trim_matches('.');
                let access_key = part.split('.').any(|segment| {
                    segment.len() == 20
                        && (segment.starts_with("AKIA") || segment.starts_with("ASIA"))
                        && segment
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                });
                let mut jwt = part.split('.');
                let header = jwt.next().unwrap_or_default();
                let payload = jwt.next();
                // Sentence punctuation can hide an empty JWT signature. Its
                // encoded header and payload are still unsuitable as a title.
                let remaining = jwt.count();
                access_key
                    || (header.starts_with("eyJ")
                        && header.len() > 3
                        && payload.is_some_and(|value| !value.is_empty())
                        && remaining <= 1)
            });
        known_format
            || (word.len() >= 32
                && word.bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || matches!(b, b'_' | b'-' | b'/' | b'+' | b'=' | b'.')
                }))
    }) {
        return GENERIC_TITLE.into();
    }
    let single = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = single.graphemes(true).take(100).collect::<String>();
    if title.is_empty() {
        GENERIC_TITLE.into()
    } else {
        title
    }
}
