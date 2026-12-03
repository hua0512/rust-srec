//! Typed errors and non-fatal diagnostics for danmaku parsing, filtering, layout, and output.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::model::InputFormat;

/// Result alias for [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// Resource budget category exceeded while parsing or constructing a [`crate::Pool`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitKind {
    /// Raw input stream byte limit (`LimitsConfig::max_input_bytes`).
    InputBytes,
    /// Decoded UTF-8 string arena byte limit (`LimitsConfig::max_arena_bytes`).
    ArenaBytes,
    /// Maximum record count in a single pool (`LimitsConfig::max_items`).
    Items,
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputBytes => f.write_str("input bytes"),
            Self::ArenaBytes => f.write_str("arena bytes"),
            Self::Items => f.write_str("items"),
        }
    }
}

/// Errors produced by the `danmaku` conversion pipeline.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid configuration parameter or invariant violation.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// Unsupported or undetectable file format.
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),

    /// Path-scoped filesystem I/O failure.
    #[error("{op} '{path}': {source}")]
    IoPath {
        /// Operation description (e.g. `"opening input"`, `"writing output"`).
        op: &'static str,
        /// Target path.
        path: PathBuf,
        /// Underlying OS I/O error.
        #[source]
        source: io::Error,
    },

    /// Stream I/O failure without an associated file path.
    #[error("stream I/O error: {0}")]
    Io(#[from] io::Error),

    /// Output file already exists while overwrite is disabled.
    #[error("output file already exists: '{0}'")]
    OutputExists(PathBuf),

    /// Malformed input encountered in strict parsing mode or unrecoverable structure.
    #[error("parse error ({format}): {detail}")]
    Parse {
        /// Format being parsed.
        format: InputFormat,
        /// Human-readable error detail.
        detail: String,
    },

    /// Input or pool exceeded configured byte or item resource budgets.
    #[error("resource limit exceeded ({kind}: limit {limit})")]
    ResourceLimitExceeded {
        /// Budget category that was exceeded.
        kind: LimitKind,
        /// Configured upper bound.
        limit: u64,
    },

    /// Invalid regex pattern in a blacklist rule.
    #[error("invalid blacklist regex '{pattern}': {source}")]
    InvalidRegex {
        /// Offending pattern text.
        pattern: String,
        /// Underlying regex compilation error.
        #[source]
        source: regex::Error,
    },
}

impl Error {
    /// Construct a path-contextualized I/O error.
    pub fn io_path(op: &'static str, path: impl AsRef<Path>, source: io::Error) -> Self {
        Self::IoPath {
            op,
            path: path.as_ref().to_path_buf(),
            source,
        }
    }
}

/// Non-fatal diagnostics surfaced during lenient parsing or deprecated option usage.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// Input stream ended prematurely (unclosed root/element tags or trailing truncation)
    /// and was recovered in [`crate::ParseMode::Lenient`].
    TruncatedInput {
        /// Format of the truncated input.
        format: InputFormat,
    },

    /// One or more malformed records were skipped in [`crate::ParseMode::Lenient`].
    SkippedMalformedRecords {
        /// Format of the input containing skipped records.
        format: InputFormat,
        /// Number of skipped malformed records in that parse pass.
        count: usize,
    },

    /// A deprecated option or flag was ignored.
    DeprecatedOption {
        /// Name of the deprecated option or flag.
        option: String,
        /// Guidance or explanation.
        message: &'static str,
    },
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TruncatedInput { format } => {
                write!(f, "recovered truncated {format} input")
            }
            Self::SkippedMalformedRecords { format, count } => {
                write!(f, "skipped {count} malformed {format} record(s)")
            }
            Self::DeprecatedOption { option, message } => {
                write!(f, "option '{option}' is deprecated: {message}")
            }
        }
    }
}
