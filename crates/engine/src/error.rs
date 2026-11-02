/// Separates an error's English sentence from a machine-readable reason a front end may state in
/// its own words (see `plan.import`). Scripts read the sentence before it; a display that does not
/// know the reason strips it.
pub const ERROR_DETAIL: char = '\u{1f}';

/// `text` up to [`ERROR_DETAIL`]: what a terminal, a log file or a script should print.
pub fn strip_detail(text: &str) -> &str {
    text.split_once(ERROR_DETAIL).map_or(text, |(body, _)| body)
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}`")]
    UnknownCommand(String),
    #[error("command `{0}` is not available right now: {1}")]
    Disabled(String, String),
    #[error("invalid parameters for `{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    #[error("no active document")]
    NoDocument,
    #[error("{0}")]
    Other(String),
    /// A command panicked; the guard kept the drawing as it was (a bug: please report it).
    #[error("internal error in `{0}` (the drawing was kept as it was): {1}")]
    Internal(String, String),
}

impl From<cadcraft_doc::DocError> for EngineError {
    fn from(e: cadcraft_doc::DocError) -> Self {
        EngineError::Other(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;
