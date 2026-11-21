//! One shared "plain output" policy for CLI tables: glyphs and color only when stdout is a
//! terminal, `NO_COLOR` is unset or empty, and `TERM` is not `dumb`.
use std::ffi::OsStr;
use std::io::IsTerminal;

/// Pure form of the policy, so it can be tested without touching the process environment.
pub(crate) fn fancy_output(stdout_tty: bool, no_color: Option<&OsStr>, term: Option<&str>) -> bool {
    stdout_tty && no_color.is_none_or(|v| v.is_empty()) && term.is_none_or(|t| t != "dumb")
}

/// Whether human tables may use Unicode status glyphs (and, later, color) on this process's stdout.
pub(crate) fn use_unicode() -> bool {
    fancy_output(
        std::io::stdout().is_terminal(),
        std::env::var_os("NO_COLOR").as_deref(),
        std::env::var("TERM").ok().as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_when_piped_no_color_or_dumb_terminal() {
        let set = Some(OsStr::new("1"));
        assert!(fancy_output(true, None, Some("xterm-256color")));
        assert!(fancy_output(true, Some(OsStr::new("")), None));
        assert!(!fancy_output(false, None, None));
        assert!(!fancy_output(true, set, None));
        assert!(!fancy_output(true, None, Some("dumb")));
    }
}
