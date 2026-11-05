use unicode_segmentation::UnicodeSegmentation;

/// Bilingual fallback kept for existing callers. Display code should localize
/// with `GENERIC_TITLE_EN` / `GENERIC_TITLE_ZH` guided by the `generic_title` flag.
pub const GENERIC_TITLE: &str = "Conversation / 對話";
pub const GENERIC_TITLE_EN: &str = "Conversation";
pub const GENERIC_TITLE_ZH: &str = "對話";

/// A record whose text starts with one of these is harness metadata (commands,
/// command output, injected reminders or instructions), never the user's prompt.
const META_PREFIXES: &[&str] = &[
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<system-reminder>",
    "<user-prompt-submit-hook>",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "<task-notification>",
    "<ide_opened_file>",
    "<ide_selection>",
    "<environment_context>",
    "<user_instructions>",
    "<user_shell_command>",
    "<turn_aborted>",
    "<INSTRUCTIONS>",
    "# AGENTS.md instructions",
    "Caveat: The messages below were generated",
];

/// Title candidate from one user record. `None` means the record is harness
/// metadata or has no visible text, so the caller keeps looking for a real prompt.
/// Raw text that `safe_title` rejects is passed through unchanged, so the later
/// screening still rejects it: a secret marker inside a tag name must not vanish
/// with the tag. Cleaned text is screened again by `safe_title` at the caller.
pub(crate) fn prompt_candidate(text: &str) -> Option<String> {
    if text.trim().is_empty() || is_meta_text(text) {
        return None;
    }
    if safe_title(Some(text), false) == GENERIC_TITLE {
        return Some(text.to_owned());
    }
    let stripped = strip_harness_tags(text);
    let cleaned = stripped.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_owned())
}

fn is_meta_text(text: &str) -> bool {
    let head = text.trim_start().as_bytes();
    META_PREFIXES.iter().any(|prefix| {
        head.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
    })
}

/// Removes harness-style tags and keeps the text between them. Only names with a
/// `-` or `_` separator qualify, so code such as `Vec<u8>` and plain HTML survive.
fn strip_harness_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match harness_tag_len(tail) {
            Some(len) => rest = &tail[len..],
            None => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Byte length of a leading `<name ...>`, `</name>` or `<name/>` tag whose name is
/// harness-style. Only ASCII delimiters are inspected, so slicing stays on boundaries.
fn harness_tag_len(tail: &str) -> Option<usize> {
    let after_open = tail.strip_prefix('<')?;
    let body = after_open.strip_prefix('/').unwrap_or(after_open);
    let end = body.find(['<', '>'])?;
    if body.as_bytes()[end] != b'>' {
        return None;
    }
    let inner = &body[..end];
    let name_len = inner
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(inner.len());
    let (name, attributes) = inner.split_at(name_len);
    let harness_name =
        name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.contains(['-', '_']);
    let well_formed =
        attributes.is_empty() || attributes.starts_with(char::is_whitespace) || attributes == "/";
    (harness_name && well_formed).then_some(tail.len() - body.len() + end + 1)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_fallback_keeps_its_value_and_offers_localized_labels() {
        assert_eq!(GENERIC_TITLE, "Conversation / 對話");
        assert_eq!(GENERIC_TITLE_EN, "Conversation");
        assert_eq!(GENERIC_TITLE_ZH, "對話");
        assert_eq!(safe_title(None, false), GENERIC_TITLE);
    }

    #[test]
    fn harness_records_are_not_prompt_candidates() {
        for text in [
            "<command-name>/clear</command-name>\n<command-message>clear</command-message>\n<command-args></command-args>",
            "  <local-command-stdout>Cleared</local-command-stdout>",
            "<local-command-caveat>Caveat: generated locally</local-command-caveat>",
            "Caveat: The messages below were generated by the user while running local commands.",
            "<system-reminder>Plan mode is active</system-reminder>",
            "<environment_context>\n  <cwd>C:\repo</cwd>\n</environment_context>",
            "<INSTRUCTIONS>\nAlways run the tests\n</INSTRUCTIONS>",
            "# AGENTS.md instructions for C:\repo\n\n<INSTRUCTIONS>",
            "<bash-stdout></bash-stdout>",
            "<foo-bar></foo-bar>",
            "",
            "   \n\t",
        ] {
            assert_eq!(prompt_candidate(text), None, "{text:?}");
        }
    }

    #[test]
    fn real_prompts_pass_with_harness_tags_removed_and_code_kept() {
        assert_eq!(
            prompt_candidate("Implement the parser"),
            Some("Implement the parser".into())
        );
        assert_eq!(
            prompt_candidate("  Fix <system-reminder>the parser</system-reminder> now "),
            Some("Fix the parser now".into())
        );
        assert_eq!(
            prompt_candidate("Why does Vec<u8> differ from <b>bold</b>?"),
            Some("Why does Vec<u8> differ from <b>bold</b>?".into())
        );
    }

    #[test]
    fn tag_stripping_is_bounded_and_keeps_malformed_text() {
        assert_eq!(strip_harness_tags("<a-b>x</a-b>"), "x");
        assert_eq!(strip_harness_tags("繁體<x-y>中文</x-y>"), "繁體中文");
        assert_eq!(strip_harness_tags("<x-y attr=\"1\">z</x-y/>"), "z");
        assert_eq!(strip_harness_tags("<x-ynospace>"), "");
        assert_eq!(strip_harness_tags("<x-y-z,w>"), "<x-y-z,w>");
        assert_eq!(strip_harness_tags("a <x-y b<c"), "a <x-y b<c");
        assert_eq!(strip_harness_tags("<x-y no close"), "<x-y no close");
    }

    #[test]
    fn secret_screening_applies_to_raw_and_cleaned_text() {
        // A marker inside a tag name is caught on the raw text before stripping.
        let raw = "Use <api_key>abc123xyz</api_key> here";
        assert_eq!(
            safe_title(prompt_candidate(raw).as_deref(), false),
            GENERIC_TITLE
        );
        // A marker assembled only after stripping is caught on the cleaned text.
        for raw in [
            "set api<x-y>_key=synthetic now",
            "<note-x>pass</note-x>word=hunter2",
        ] {
            let cleaned = prompt_candidate(raw);
            assert!(cleaned.is_some(), "{raw:?}");
            assert_eq!(
                safe_title(cleaned.as_deref(), false),
                GENERIC_TITLE,
                "{raw:?}"
            );
        }
    }
}
