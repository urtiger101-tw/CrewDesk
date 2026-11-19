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
}
