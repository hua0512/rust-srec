//! When a failure is a CDN's fault.
//!
//! A CDN that is blamed goes on cooldown in the [`super::CdnHealthRegistry`],
//! which moves later attempts to another one. A wrong verdict therefore costs a
//! healthy server, so a failure counts only while nothing else explains it:
//!
//! - The download failed in a way its server can cause
//!   ([`download_failure_points_at_cdn`]), and the platform answers the next
//!   live check that the broadcast is still on. When it cannot be reached
//!   either ([`shows_connection_trouble`]), the connection is the likely cause,
//!   and when the broadcast is off, its end is. The registry then takes the
//!   blame back.
//! - The platform gave no URL for the CDN, but gave one for another CDN of the
//!   same quality ([`cdns_without_url`]). When it refuses every CDN, the
//!   quality or the account is the cause.

use platforms_parser::extractor::error::ExtractorError;
use platforms_parser::media::StreamInfo;

use super::DownloadFailureKind;
use super::stream_selector::{canonical_cdn_key, is_same_quality};
use crate::Error;

/// Whether the server of a failed download may be what made it fail.
///
/// Auth (`401`), managed-credential, rate-limit, unsupported-stream, config,
/// local I/O, pipeline-processing, and cancellation errors are excluded.
#[must_use]
pub fn download_failure_points_at_cdn(kind: DownloadFailureKind) -> bool {
    match kind {
        DownloadFailureKind::Network
        | DownloadFailureKind::HttpServerError { .. }
        | DownloadFailureKind::SourceUnavailable
        | DownloadFailureKind::ProcessExit { .. } => true,
        DownloadFailureKind::HttpClientError { status } => status != 401,
        DownloadFailureKind::CredentialRecovery
        | DownloadFailureKind::CredentialUnavailable
        | DownloadFailureKind::RateLimited
        | DownloadFailureKind::Io
        | DownloadFailureKind::OutputRootUnavailable { .. }
        | DownloadFailureKind::Configuration
        | DownloadFailureKind::UnsupportedStream
        | DownloadFailureKind::Processing
        | DownloadFailureKind::Cancelled
        | DownloadFailureKind::Other => false,
    }
}

/// The CDNs among `refused` that the platform gave no URL for although it
/// resolved `requested`, a stream of the same quality, to `resolved`.
pub(crate) fn cdns_without_url(
    refused: &[&StreamInfo],
    requested: &StreamInfo,
    resolved: &StreamInfo,
) -> Vec<String> {
    let served = canonical_cdn_key(resolved);
    let mut cdns = Vec::new();
    for stream in refused {
        if is_same_quality(stream, requested)
            && let Some(cdn) = canonical_cdn_key(stream)
            && served.as_ref() != Some(&cdn)
            && !cdns.contains(&cdn)
        {
            cdns.push(cdn);
        }
    }
    cdns
}

/// What a live check showed that explains the failed downloads before it, so
/// that their CDNs are not to blame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OtherCause {
    /// The platform could not be reached either.
    Connection,
    /// The broadcast is off. The streamer may be back before the session ends,
    /// and the CDN is then as good as any other.
    BroadcastEnded,
}

impl OtherCause {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Connection => "the platform could not be reached either",
            Self::BroadcastEnded => "the broadcast is off",
        }
    }
}

/// Whether a live check failed without an answer from the platform, as it does
/// when this machine is offline.
pub(crate) fn shows_connection_trouble(error: &Error) -> bool {
    matches!(
        error,
        Error::Extractor(ExtractorError::HttpError(error))
            if error.is_connect() || error.is_timeout()
    )
}
