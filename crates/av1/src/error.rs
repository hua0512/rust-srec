//! Error types for AV1 bitstream operations.

use thiserror::Error;

/// Errors that can occur while parsing and writing AV1 data.
#[derive(Error, Debug)]
pub enum Av1Error {
    /// An I/O error occurred.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Invalid OBU data.
    #[error("invalid OBU: {0}")]
    InvalidObu(String),

    /// Unexpected end of data.
    #[error("unexpected end of data: expected {expected} bytes, got {actual}")]
    UnexpectedEof {
        /// Expected number of bytes.
        expected: usize,
        /// Actual number of bytes available.
        actual: usize,
    },
}

/// Result type alias for AV1 operations.
pub type Result<T> = std::result::Result<T, Av1Error>;
