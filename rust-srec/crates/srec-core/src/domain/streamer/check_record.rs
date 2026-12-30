//! Domain representation of one monitor poll outcome.

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

/// Maximum length in bytes of a persisted transient-error message.
pub const MAX_ERROR_MESSAGE_LEN: usize = 512;

/// A non-recoverable platform condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FatalErrorType {
    NotFound,
    Banned,
    AgeRestricted,
    RegionLocked,
    Private,
    UnsupportedPlatform,
}

impl FatalErrorType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotFound => "NotFound",
            Self::Banned => "Banned",
            Self::AgeRestricted => "AgeRestricted",
            Self::RegionLocked => "RegionLocked",
            Self::Private => "Private",
            Self::UnsupportedPlatform => "UnsupportedPlatform",
        }
    }
}

/// Compact stream descriptor that deliberately excludes source URLs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectedStreamSummary {
    pub quality: String,
    pub stream_format: String,
    pub media_format: String,
    pub bitrate: u64,
    pub codec: String,
    pub fps: f64,
}

/// Reason a filtered observation was produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterCause {
    OutOfSchedule,
    TitleMismatch,
    CategoryMismatch,
}

impl FilterCause {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OutOfSchedule => "OutOfSchedule",
            Self::TitleMismatch => "TitleMismatch",
            Self::CategoryMismatch => "CategoryMismatch",
        }
    }
}

/// Non-fatal reason a room or broadcast cannot currently be recorded.
///
/// Monitoring continues automatically so recording resumes once the
/// restriction lifts or a normal broadcast starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnrecordableReason {
    Banned,
    Hidden,
    PasswordProtected,
    DrmProtected,
    Forbidden,
    PermissionRestricted,
}

impl UnrecordableReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Banned => "banned",
            Self::Hidden => "hidden",
            Self::PasswordProtected => "password_protected",
            Self::DrmProtected => "drm_protected",
            Self::Forbidden => "forbidden",
            Self::PermissionRestricted => "permission_restricted",
        }
    }
}

/// How the streamer's account figured in the check that found a room
/// unrecordable. A room some viewers may watch needs a different fix in each
/// case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckAccount {
    /// No account is selected.
    None,
    /// An account is selected, but its usage leaves out live checks.
    Unused,
    /// Accounts are selected, but none could be used.
    Unavailable,
    /// The check used the account.
    Used,
}

impl CheckAccount {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Unused => "unused",
            Self::Unavailable => "unavailable",
            Self::Used => "used",
        }
    }
}

/// Diagnostic details for a room that is temporarily unrecordable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnrecordableInfo {
    pub reason: UnrecordableReason,
    /// Optional timestamp when the restriction is scheduled to lift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<CheckAccount>,
}

/// Outcome of a single monitor poll.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CheckOutcome {
    Live {
        title: String,
        category: Option<String>,
        viewer_count: Option<u64>,
        candidates: Vec<SelectedStreamSummary>,
        selected_stream: Option<SelectedStreamSummary>,
    },
    Offline {
        unrecordable: Option<UnrecordableInfo>,
    },
    Filtered {
        reason: FilterCause,
        title: String,
        category: Option<String>,
    },
    FatalError {
        kind: FatalErrorType,
    },
    TransientError {
        message: String,
    },
}

impl CheckOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Live { .. } => "live",
            Self::Offline { .. } => "offline",
            Self::Filtered { .. } => "filtered",
            Self::FatalError { .. } => "fatal_error",
            Self::TransientError { .. } => "transient_error",
        }
    }
}

/// How the monitor obtained a poll's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckSource {
    /// The streamer's own status check.
    Individual,
    /// A platform batch status call covering many streamers reported the
    /// streamer offline, so its own check did not run.
    Batch,
}

impl CheckSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Individual => "individual",
            Self::Batch => "batch",
        }
    }
}

/// One timestamped monitor poll outcome for a streamer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckRecord {
    pub streamer_id: String,
    pub checked_at: Timestamp,
    pub duration: SignedDuration,
    pub outcome: CheckOutcome,
    pub source: CheckSource,
}

impl CheckRecord {
    pub fn new(
        streamer_id: impl Into<String>,
        checked_at: Timestamp,
        duration: SignedDuration,
        outcome: CheckOutcome,
        source: CheckSource,
    ) -> Self {
        Self {
            streamer_id: streamer_id.into(),
            checked_at,
            duration,
            outcome,
            source,
        }
    }

    pub fn from_error(
        streamer_id: impl Into<String>,
        checked_at: Timestamp,
        duration: SignedDuration,
        error: &str,
    ) -> Self {
        Self::new(
            streamer_id,
            checked_at,
            duration,
            CheckOutcome::TransientError {
                message: crate::utils::text::truncate_bytes(error, MAX_ERROR_MESSAGE_LEN),
            },
            CheckSource::Individual,
        )
    }
}
