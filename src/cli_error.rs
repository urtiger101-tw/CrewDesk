//! Client-side usage errors. `run` exits 2 for these (a usage or environment problem found
//! before any side effect: no daemon spawned, no session created) and 1 for everything else.
use std::fmt;

#[derive(Debug)]
pub(crate) struct UsageError(pub(crate) String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// A usage error as an `anyhow::Error`, so it can travel through `Result<()>` call chains.
pub(crate) fn usage(message: impl Into<String>) -> anyhow::Error {
    UsageError(message.into()).into()
}

/// `bail!` for a usage error: return it from the enclosing `anyhow::Result` function.
macro_rules! usage_bail {
    ($($arg:tt)*) => {
        return Err($crate::cli_error::usage(format!($($arg)*)))
    };
}

/// `ensure!` for a usage error.
macro_rules! usage_ensure {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            $crate::cli_error::usage_bail!($($arg)*);
        }
    };
}

pub(crate) use {usage_bail, usage_ensure};

/// Levenshtein distance (insert, delete, substitute) between two strings.
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// The closest known command within edit distance 2 ("did you mean"). Short inputs are matched
/// more strictly so `ls` or `a` typos do not suggest unrelated commands.
pub(crate) fn suggest<'a>(
    input: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let input = input.to_ascii_lowercase();
    if input.chars().count() < 3 || input.starts_with('-') {
        return None;
    }
    let limit = if input.chars().count() <= 4 { 1 } else { 2 };
    candidates
        .into_iter()
        .map(|c| (edit_distance(&input, c), c))
        .filter(|(d, c)| *d > 0 && *d <= limit && c.chars().count() >= 3)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// Process exit code for an error that reached the top-level handler.
pub(crate) fn exit_code(error: &anyhow::Error) -> i32 {
    if error.downcast_ref::<UsageError>().is_some() {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usage_errors_exit_2() {
        assert_eq!(
            exit_code(&usage("usage: crewdesk-hub kill-session -t NAME")),
            2
        );
        assert_eq!(exit_code(&anyhow::anyhow!("can't find session: x")), 1);
        let api: anyhow::Error = crate::api::ApiError::new("server_not_running", "down").into();
        assert_eq!(exit_code(&api), 1);
        assert_eq!(usage("bad").to_string(), "bad");
    }

    #[test]
    fn suggests_close_commands_only() {
        let names = ["doctor", "status", "kill-session", "pane"];
        assert_eq!(edit_distance("docter", "doctor"), 1);
        assert_eq!(suggest("docter", names), Some("doctor"));
        assert_eq!(suggest("statsu", names), Some("status"));
        assert_eq!(suggest("kill-sesion", names), Some("kill-session"));
        assert_eq!(suggest("frobnicate", names), None);
        assert_eq!(suggest("doctor", names), None);
        assert_eq!(suggest("--doctr", names), None);
        assert_eq!(suggest("ls", names), None);
    }
}
