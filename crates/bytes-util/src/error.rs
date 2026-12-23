/// Why a header could not be read or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The data ends inside the header.
    #[error("unexpected end of data")]
    UnexpectedEnd,
    /// The named element has a value its specification does not allow.
    #[error("invalid {0}")]
    Invalid(&'static str),
}

/// Result of reading or writing a header.
pub type Result<T> = std::result::Result<T, Error>;
