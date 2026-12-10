use std::fmt;
use std::path::PathBuf;

/// A gRPC status code other than `OK`.
///
/// Failures that never reached a gRPC status are mapped the way gRPC clients
/// map them: a connection failure or a stream cut short is
/// [`Code::Unavailable`], a timeout is [`Code::DeadlineExceeded`], and a reply
/// the client cannot decode is [`Code::Internal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    Cancelled = 1,
    Unknown = 2,
    InvalidArgument = 3,
    DeadlineExceeded = 4,
    NotFound = 5,
    AlreadyExists = 6,
    PermissionDenied = 7,
    ResourceExhausted = 8,
    FailedPrecondition = 9,
    Aborted = 10,
    OutOfRange = 11,
    Unimplemented = 12,
    Internal = 13,
    Unavailable = 14,
    DataLoss = 15,
    Unauthenticated = 16,
}

impl Code {
    /// The code for a `grpc-status` value, or `None` for `0` (OK). Values
    /// outside the gRPC range are [`Code::Unknown`].
    pub fn from_status(status: u32) -> Option<Self> {
        Some(match status {
            0 => return None,
            1 => Code::Cancelled,
            3 => Code::InvalidArgument,
            4 => Code::DeadlineExceeded,
            5 => Code::NotFound,
            6 => Code::AlreadyExists,
            7 => Code::PermissionDenied,
            8 => Code::ResourceExhausted,
            9 => Code::FailedPrecondition,
            10 => Code::Aborted,
            11 => Code::OutOfRange,
            12 => Code::Unimplemented,
            13 => Code::Internal,
            14 => Code::Unavailable,
            15 => Code::DataLoss,
            16 => Code::Unauthenticated,
            _ => Code::Unknown,
        })
    }

    /// The `grpc-status` value of this code.
    pub fn status(self) -> u32 {
        self as u32
    }

    /// The canonical gRPC name, such as `PERMISSION_DENIED`.
    pub fn name(self) -> &'static str {
        match self {
            Code::Cancelled => "CANCELLED",
            Code::Unknown => "UNKNOWN",
            Code::InvalidArgument => "INVALID_ARGUMENT",
            Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
            Code::NotFound => "NOT_FOUND",
            Code::AlreadyExists => "ALREADY_EXISTS",
            Code::PermissionDenied => "PERMISSION_DENIED",
            Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
            Code::FailedPrecondition => "FAILED_PRECONDITION",
            Code::Aborted => "ABORTED",
            Code::OutOfRange => "OUT_OF_RANGE",
            Code::Unimplemented => "UNIMPLEMENTED",
            Code::Internal => "INTERNAL",
            Code::Unavailable => "UNAVAILABLE",
            Code::DataLoss => "DATA_LOSS",
            Code::Unauthenticated => "UNAUTHENTICATED",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Every failure this crate reports. No variant carries the API token.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A call ended without an `OK` status.
    #[error("{method} failed with {code}{}", message_suffix(.message))]
    Rpc {
        /// The RPC name, such as `StartRemoteUpload`.
        method: &'static str,
        code: Code,
        /// The server's `grpc-message`, percent-decoded, or a description of
        /// the transport failure.
        message: String,
    },
    /// The call succeeded at the gRPC level, but the reply reports that the
    /// server did not do what was asked, such as a `CreateFolder` result with
    /// `success = false`.
    #[error("{method} was refused{}", message_suffix(.message))]
    Rejected {
        method: &'static str,
        message: String,
    },
    /// The server URL is not an `http` or `https` URL this client accepts.
    #[error("invalid server URL: {0}")]
    InvalidServerUrl(&'static str),
    /// The API token cannot be sent in an HTTP header.
    #[error("the API token contains characters that an HTTP header cannot carry")]
    InvalidToken,
    /// Reading a local file failed.
    #[error("could not read {}: {source}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// Hashing stopped because the caller cancelled it.
    #[error("hashing was cancelled")]
    Cancelled,
}

fn message_suffix(message: &str) -> String {
    if message.is_empty() {
        String::new()
    } else {
        format!(": {message}")
    }
}

impl Error {
    /// The gRPC status code of a failed call.
    pub fn code(&self) -> Option<Code> {
        match self {
            Error::Rpc { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// The RPC a call failure belongs to.
    pub fn method(&self) -> Option<&'static str> {
        match self {
            Error::Rpc { method, .. } | Error::Rejected { method, .. } => Some(method),
            _ => None,
        }
    }

    /// The server did not accept the API token.
    pub fn is_unauthenticated(&self) -> bool {
        self.code() == Some(Code::Unauthenticated)
    }

    /// The API token lacks a permission this call needs.
    pub fn is_permission_denied(&self) -> bool {
        self.code() == Some(Code::PermissionDenied)
    }

    /// The server does not know this RPC, as an older CloudDrive2 version
    /// answers for the remote upload calls.
    pub fn is_unimplemented(&self) -> bool {
        self.code() == Some(Code::Unimplemented)
    }

    /// The server reports that the path, task or upload does not exist.
    pub fn is_not_found(&self) -> bool {
        self.code() == Some(Code::NotFound)
    }

    /// The failure may go away when the call is repeated: the server was
    /// unreachable, timed out or dropped the connection, or aborted the call.
    pub fn is_transient(&self) -> bool {
        matches!(
            self.code(),
            Some(Code::Unavailable | Code::DeadlineExceeded | Code::Aborted)
        )
    }
}

/// A status before it is attached to the RPC it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) code: Code,
    pub(crate) message: String,
}

impl Status {
    pub(crate) fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn into_error(self, method: &'static str) -> Error {
        Error::Rpc {
            method,
            code: self.code,
            message: self.message,
        }
    }
}
