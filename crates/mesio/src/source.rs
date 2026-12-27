//! The sources of a session and the order it tries them in.
//!
//! A session only remembers what happened to its own sources. Which server to
//! prefer or to rest, across sessions, is for the caller to decide through the
//! priorities it gives.

use std::collections::HashSet;

use tracing::debug;
use url::Url;

use crate::DownloadError;
use crate::error::is_permanent_client_error;

/// Represents a content source (URL) with priority
#[derive(Clone)]
pub struct ContentSource {
    /// The URL of the content source
    pub url: String,
    /// Priority of the source (lower number = higher priority)
    pub priority: u8,
    /// Human-readable label for this source
    pub label: Option<String>,
}

impl std::fmt::Debug for ContentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentSource")
            .field("url", &crate::redact::redact_url_for_log(&self.url))
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

impl ContentSource {
    /// Create a new content source with the given URL and priority
    pub fn new(url: impl Into<String>, priority: u8) -> Self {
        Self {
            url: url.into(),
            priority,
            label: None,
        }
    }

    /// Set a label for this source
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// The sources of one session.
pub(crate) struct SourcePool {
    /// Best first.
    sources: Vec<ContentSource>,
    /// URLs tried since media last arrived.
    tried: HashSet<String>,
    /// URLs that failed in a way that trying again cannot change.
    invalid: HashSet<String>,
    attempts: u32,
}

/// One try of a source.
pub(crate) struct SourceAttempt {
    pub(crate) url: Url,
    /// `url` as the caller gave it.
    pub(crate) original_url: String,
    pub(crate) priority: u8,
    pub(crate) label: Option<String>,
    /// Counts the attempts of the session from 1.
    pub(crate) number: u32,
}

impl std::fmt::Debug for SourcePool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourcePool")
            .field("source_count", &self.sources.len())
            .finish_non_exhaustive()
    }
}

impl SourcePool {
    pub(crate) fn new(mut sources: Vec<ContentSource>) -> Self {
        sources.sort_by_key(|source| source.priority);
        Self {
            sources,
            tried: HashSet::new(),
            invalid: HashSet::new(),
            attempts: 0,
        }
    }

    /// The best source not tried since media last arrived, or `None` when
    /// there is none left.
    pub(crate) fn next_attempt(&mut self) -> Result<Option<SourceAttempt>, DownloadError> {
        let Some(source) = self
            .sources
            .iter()
            .find(|source| !self.tried.contains(&source.url) && !self.invalid.contains(&source.url))
            .cloned()
        else {
            return Ok(None);
        };
        let url = Url::parse(&source.url)
            .map_err(|e| DownloadError::invalid_url(source.url.clone(), e.to_string()))?;
        self.tried.insert(source.url.clone());
        self.attempts = self.attempts.saturating_add(1);
        Ok(Some(SourceAttempt {
            url,
            original_url: source.url,
            priority: source.priority,
            label: source.label,
            number: self.attempts,
        }))
    }

    /// `attempt` delivered media, so the sources that failed before it get
    /// another try when it breaks off.
    pub(crate) fn delivered(&mut self, attempt: &SourceAttempt) {
        self.tried.clear();
        self.tried.insert(attempt.original_url.clone());
    }

    pub(crate) fn failed(&mut self, attempt: &SourceAttempt, error: &DownloadError) {
        let invalid = match error {
            DownloadError::Network { source } => {
                source.status().is_some_and(is_permanent_client_error)
            }
            error => error.is_non_recoverable_source_error(),
        };
        if invalid {
            self.invalid.insert(attempt.original_url.clone());
        }
        debug!(
            url = %crate::redact::redact_url_for_log(&attempt.original_url),
            attempt = attempt.number,
            invalid,
            "source failed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;

    const FIRST: &str = "https://a.example/live.m3u8?token=1";
    const SECOND: &str = "https://b.example/live.m3u8";

    fn next(pool: &mut SourcePool) -> Option<SourceAttempt> {
        pool.next_attempt().unwrap()
    }

    /// After the second source delivered media and broke off, the first one is
    /// tried again, unless its failure said that its URL can never work.
    #[test]
    fn a_failed_source_returns_after_another_delivered_unless_its_url_is_invalid() {
        for (status, returns) in [
            (StatusCode::UNAUTHORIZED, true),
            (StatusCode::FORBIDDEN, true),
            (StatusCode::NOT_FOUND, true),
            (StatusCode::REQUEST_TIMEOUT, true),
            (StatusCode::TOO_EARLY, true),
            (StatusCode::TOO_MANY_REQUESTS, true),
            (StatusCode::BAD_GATEWAY, true),
            (StatusCode::BAD_REQUEST, false),
            (StatusCode::GONE, false),
        ] {
            let mut pool = SourcePool::new(vec![
                ContentSource::new(SECOND, 1),
                ContentSource::new(FIRST, 0),
            ]);
            let first = next(&mut pool).unwrap();
            assert_eq!((first.original_url.as_str(), first.number), (FIRST, 1));
            let error = DownloadError::http_status(status, FIRST, "initial_request");
            pool.failed(&first, &error);

            let second = next(&mut pool).unwrap();
            assert_eq!((second.original_url.as_str(), second.number), (SECOND, 2));
            assert!(next(&mut pool).is_none(), "{status}: both were tried");

            pool.delivered(&second);
            let error = DownloadError::http_status(StatusCode::BAD_GATEWAY, SECOND, "segment");
            pool.failed(&second, &error);
            let again = next(&mut pool).map(|attempt| attempt.original_url);
            assert_eq!(again.as_deref(), returns.then_some(FIRST), "{status}");
            assert!(next(&mut pool).is_none(), "{status}");
        }
    }
}
