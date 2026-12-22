//! Cookies that media servers set while a playback is relayed.
//!
//! Some CDNs hand out a session cookie with the HLS playlist and refuse segment
//! requests without it. The relay withholds `Set-Cookie` from the browser, so it
//! has to return such cookies to the media server itself.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use reqwest::cookie::{CookieStore, Jar};
use reqwest::header::{COOKIE, HeaderMap, HeaderValue, SET_COOKIE};
use tokio::time::Instant;

const MAX_PLAYBACKS: usize = 1024;
const IDLE_EXPIRY: Duration = Duration::from_secs(15 * 60);

/// Identifies one playback. The relay's HTTP clients are shared by every
/// viewer, so cookies are kept per playback: neither another user nor another
/// account's playback of the same media sees them.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum PlaybackKey {
    /// The handle of a managed playback.
    Managed(String),
    /// A plain relay. Links in a rewritten manifest repeat the manifest's
    /// source URL and headers, which ties their requests to it.
    Plain {
        principal: String,
        source_url: String,
        headers: Option<String>,
    },
}

struct Entry {
    jar: Arc<Jar>,
    used: Instant,
}

/// Cookie jars by playback, bounded in number and dropped once idle.
#[derive(Clone, Default)]
pub struct UpstreamCookies {
    jars: Arc<Mutex<HashMap<PlaybackKey, Entry>>>,
}

impl UpstreamCookies {
    pub(super) fn playback(&self, key: PlaybackKey) -> PlaybackCookies {
        PlaybackCookies {
            store: self.clone(),
            key,
        }
    }

    fn find(&self, key: &PlaybackKey) -> Option<Arc<Jar>> {
        let mut jars = self.jars.lock();
        let entry = jars.get_mut(key)?;
        let now = Instant::now();
        if now.duration_since(entry.used) >= IDLE_EXPIRY {
            jars.remove(key);
            return None;
        }
        entry.used = now;
        Some(entry.jar.clone())
    }

    fn find_or_create(&self, key: &PlaybackKey) -> Arc<Jar> {
        if let Some(jar) = self.find(key) {
            return jar;
        }
        let mut jars = self.jars.lock();
        let now = Instant::now();
        jars.retain(|_, entry| now.duration_since(entry.used) < IDLE_EXPIRY);
        if jars.len() >= MAX_PLAYBACKS
            && !jars.contains_key(key)
            && let Some(oldest) = jars
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
        {
            jars.remove(&oldest);
        }
        jars.entry(key.clone())
            .or_insert_with(|| Entry {
                jar: Arc::default(),
                used: now,
            })
            .jar
            .clone()
    }
}

/// The cookies of one playback.
pub(super) struct PlaybackCookies {
    store: UpstreamCookies,
    key: PlaybackKey,
}

impl PlaybackCookies {
    /// Adds the cookies kept for `target` to `headers`. They replace cookies of
    /// the same name, since the media server set them more recently.
    pub(super) fn attach(&self, target: &url::Url, headers: &mut HeaderMap) {
        let Some(stored) = self
            .store
            .find(&self.key)
            .and_then(|jar| jar.cookies(target))
        else {
            return;
        };
        let Ok(stored) = stored.to_str() else {
            return;
        };
        let own = headers.get(COOKIE).and_then(|value| value.to_str().ok());
        let merged = srec_core::domain::credential::merge_cookie_updates(stored, own);
        if let Ok(mut value) = HeaderValue::from_str(&merged) {
            value.set_sensitive(true);
            headers.insert(COOKIE, value);
        }
    }

    /// Keeps the cookies a response from `target` set.
    pub(super) fn record(&self, target: &url::Url, response: &HeaderMap) {
        let mut set = response.get_all(SET_COOKIE).iter().peekable();
        if set.peek().is_some() {
            self.store
                .find_or_create(&self.key)
                .set_cookies(&mut set, target);
        }
    }
}
