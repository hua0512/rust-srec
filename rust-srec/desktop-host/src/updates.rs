use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::desktop_notifications::{APP_DISPLAY_NAME, DesktopNotification};
use crate::desktop_settings::{BackendMode, DesktopSettings};
use crate::host::HostState;
use crate::i18n::{DesktopLocale, t_str_in};
use crate::protocol::Event;

/// How long after the start the automatic check waits, so it does not compete
/// with the backend starting its recordings.
const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(12);

const GITHUB_RELEASES_API_URL: &str =
    "https://api.github.com/repos/hua0512/rust-srec/releases?per_page=50";
const LICENSE_OFFLINE_ENV: &str = "RUST_SREC_LICENSE_OFFLINE";
const RELEASE_TAG_PREFIX: &str = "rust-srec-v";
const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a check made in local mode waits for the built-in backend to
/// finish starting, since only the started backend can say which proxy to
/// use. Starting includes database migrations, which can be slow on a large
/// database after an upgrade; a boot still running after this is reported as
/// such, and the user can check again.
const UPDATE_CHECK_BOOT_WAIT: Duration = Duration::from_secs(60);
const MAX_NOTES_EXCERPT_CHARS: usize = 400;
/// Maximum integer representable without precision loss in JavaScript (`Number.MAX_SAFE_INTEGER`).
const MAX_SAFE_JS_INTEGER: i64 = 9_007_199_254_740_991;
/// Upper bound on the release-list body. Fifty releases with their asset lists
/// come to about 1.5 MB, so this leaves room to grow while refusing an
/// unbounded response.
const MAX_RELEASES_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitHubRelease {
    pub tag_name: String,
    pub html_url: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct CompactUpdateFeed {
    pub version: String,
    #[serde(default)]
    pub build_date: Option<i64>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub notes_excerpt: Option<String>,
    pub release_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub published_at: Option<String>,
    pub notes_excerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_date: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered_by_license: Option<bool>,
}

fn is_valid_https_url(raw: &str) -> bool {
    raw.starts_with("https://")
        && !raw.chars().any(|c| c.is_whitespace() || c.is_control())
        && url::Url::parse(raw).ok().is_some_and(|url| {
            url.scheme() == "https"
                && url.host_str().is_some_and(|host| !host.is_empty())
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn resolve_update_feed_url(configured: Option<&str>) -> Result<&str, String> {
    let Some(trimmed) = configured.map(str::trim).filter(|url| !url.is_empty()) else {
        return Ok(GITHUB_RELEASES_API_URL);
    };
    if !is_valid_https_url(trimmed) {
        return Err("Configured update feed URL must be a valid https:// URL".to_string());
    }
    Ok(trimmed)
}

fn update_feed_url() -> Result<&'static str, String> {
    resolve_update_feed_url(option_env!("SREC_UPDATE_FEED_URL"))
}

fn is_truthy_env_value(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Returns `true` when offline mode is enabled via `RUST_SREC_LICENSE_OFFLINE`,
/// so automatic background update checks skip outbound network requests.
fn is_offline_mode() -> bool {
    is_truthy_env_value(std::env::var(LICENSE_OFFLINE_ENV).ok().as_deref())
}

/// Whether the background startup check should surface an update notification
/// (both the in-app update event and, when hidden, the native OS notification).
///
/// Releases outside the license update coverage window (`Some(false)`) are
/// suppressed on automatic startup checks so users are not repeatedly prompted
/// on launch to install an uncovered build. Manual checks from the tray menu
/// or Settings still report the update with a renewal warning.
fn should_notify_startup_update(info: &DesktopUpdateInfo, skipped_version: Option<&str>) -> bool {
    info.update_available
        && skipped_version != Some(info.latest_version.as_str())
        && info.covered_by_license != Some(false)
}

fn update_available_notification(
    info: &DesktopUpdateInfo,
    locale: DesktopLocale,
) -> DesktopNotification {
    let body = if info.covered_by_license == Some(false) {
        t_str_in!(
            locale,
            "notifications.update_available_uncovered_body",
            latest = info.latest_version.as_str(),
            current = info.current_version.as_str()
        )
    } else {
        t_str_in!(
            locale,
            "notifications.update_available_body",
            latest = info.latest_version.as_str(),
            current = info.current_version.as_str()
        )
    };

    DesktopNotification::new(
        t_str_in!(locale, "notifications.update_available_title"),
        body,
    )
}

/// Parse a `major.minor.patch` version, ignoring build metadata. Returns the
/// core triple and whether a pre-release identifier (`-rc.1`) follows it.
fn parse_version(raw: &str) -> Option<((u64, u64, u64), bool)> {
    let trimmed = raw.trim();
    let without_build = trimmed.split_once('+').map_or(trimmed, |(core, _)| core);
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, _)) => (core, true),
        None => (without_build, false),
    };

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }

    Some(((major, minor, patch), prerelease))
}

/// Parse a stable `major.minor.patch` version, rejecting pre-releases.
fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    match parse_version(raw)? {
        (version, false) => Some(version),
        (_, true) => None,
    }
}

/// Return `true` when the stable `candidate` is newer than `current`. A
/// pre-release `current` ranks below the stable release with the same core, so
/// `0.9.0-rc.1` is offered `0.9.0`.
fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_version(current), parse_semver(candidate)) {
        (Some((current_ver, current_pre)), Some(candidate_ver)) => {
            candidate_ver > current_ver || (current_pre && candidate_ver == current_ver)
        }
        _ => false,
    }
}

fn truncate_notes_excerpt(body: Option<&str>) -> Option<String> {
    let trimmed = body?.trim();
    if trimmed.is_empty() {
        return None;
    }

    let total_chars = trimmed.chars().count();
    if total_chars <= MAX_NOTES_EXCERPT_CHARS {
        return Some(trimmed.to_string());
    }

    let prefix: String = trimmed
        .chars()
        .take(MAX_NOTES_EXCERPT_CHARS.saturating_sub(3))
        .collect();
    Some(format!("{}...", prefix.trim_end()))
}

/// Select the highest stable `rust-srec-v*` release from the GitHub release list.
fn select_latest_release(
    releases: &[GitHubRelease],
    current_version: &str,
) -> Option<DesktopUpdateInfo> {
    let (latest_tuple, best) = releases
        .iter()
        .filter(|release| {
            !release.draft && !release.prerelease && release.html_url.starts_with("https://")
        })
        .filter_map(|release| {
            let version_str = release.tag_name.strip_prefix(RELEASE_TAG_PREFIX)?;
            let parsed = parse_semver(version_str)?;
            Some((parsed, release))
        })
        .max_by_key(|(parsed, _)| *parsed)?;

    let latest_version = format!("{}.{}.{}", latest_tuple.0, latest_tuple.1, latest_tuple.2);
    let update_available = is_newer_version(current_version, &latest_version);

    Some(DesktopUpdateInfo {
        current_version: current_version.to_string(),
        latest_version,
        update_available,
        release_url: best.html_url.clone(),
        published_at: best.published_at.clone(),
        notes_excerpt: truncate_notes_excerpt(best.body.as_deref()),
        build_date: None,
        covered_by_license: None,
    })
}

/// Evaluate whether a release built at `build_date` is covered by a license
/// whose included updates extend through `updates_until` (inclusive, Unix
/// timestamps in seconds). Returns `None` when either timestamp is unavailable.
fn is_covered_by_license(build_date: Option<i64>, updates_until: Option<i64>) -> Option<bool> {
    Some(build_date? <= updates_until?)
}

/// Validate and convert a compact single-release update feed into [`DesktopUpdateInfo`].
fn parse_compact_release(
    feed: &CompactUpdateFeed,
    current_version: &str,
    updates_until: Option<i64>,
) -> Result<DesktopUpdateInfo, String> {
    let parsed_version = parse_semver(&feed.version).ok_or_else(|| {
        format!(
            "Compact update feed version '{}' is not a valid stable semver",
            feed.version.trim()
        )
    })?;

    if let Some(ts) = feed.build_date
        && !(1..=MAX_SAFE_JS_INTEGER).contains(&ts)
    {
        return Err(format!(
            "Compact update feed build_date {ts} must be between 1 and {MAX_SAFE_JS_INTEGER}"
        ));
    }

    let release_url = feed.release_url.trim();
    if !is_valid_https_url(release_url) {
        return Err("Compact update feed release_url must be a valid https:// URL".to_string());
    }

    let latest_version = format!(
        "{}.{}.{}",
        parsed_version.0, parsed_version.1, parsed_version.2
    );
    let update_available = is_newer_version(current_version, &latest_version);
    let published_at = feed
        .published_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    Ok(DesktopUpdateInfo {
        current_version: current_version.to_string(),
        latest_version,
        update_available,
        release_url: release_url.to_string(),
        published_at,
        notes_excerpt: truncate_notes_excerpt(feed.notes_excerpt.as_deref()),
        build_date: feed.build_date,
        covered_by_license: is_covered_by_license(feed.build_date, updates_until),
    })
}

/// Parse an update feed JSON body in either the compact object format or the
/// default GitHub Releases array format.
fn parse_update_feed_response(
    body: &[u8],
    current_version: &str,
    updates_until: Option<i64>,
) -> Result<DesktopUpdateInfo, String> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    match body
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
    {
        Some(b'{') => {
            let feed = serde_json::from_slice::<CompactUpdateFeed>(body)
                .map_err(|error| format!("Failed to parse compact update feed: {error}"))?;
            parse_compact_release(&feed, current_version, updates_until)
        }
        Some(b'[') => {
            let releases = serde_json::from_slice::<Vec<GitHubRelease>>(body)
                .map_err(|error| format!("Failed to parse GitHub releases response: {error}"))?;
            select_latest_release(&releases, current_version)
                .ok_or_else(|| "No published Rust-Srec release found".to_string())
        }
        _ => Err("Failed to parse update feed response: expected JSON array or object".to_string()),
    }
}

/// Returns the active license's update coverage cutoff (Unix timestamp in
/// seconds), when known. Open-source builds have no license cutoff.
fn license_updates_until(_state: &HostState) -> Option<i64> {
    None
}

/// The client the update check connects with, chosen by
/// [`rust_srec::backend::release_check_client`] from the backend whose
/// settings apply:
///
/// - Remote mode has no built-in backend and no proxy settings to read.
/// - In local mode the check first waits, for at most
///   [`UPDATE_CHECK_BOOT_WAIT`], until the boot task has returned (or its
///   sender is gone), so a check made during startup does not go out before
///   the settings can be read. A boot still running after the wait, or an
///   exit that has begun, fails the check without making a request. The boot
///   task stores the backend before
///   it looks at the outcome of its start, so most failed starts still have
///   one; only a start that failed before its services existed has none.
async fn update_check_client(state: &HostState) -> Result<reqwest::Client, String> {
    let backend = if state.active_backend_mode == BackendMode::Remote {
        None
    } else {
        if !state.boot_returned_within(UPDATE_CHECK_BOOT_WAIT).await {
            return Err("The built-in backend is still starting".to_string());
        }
        // An exit stops the boot task, which ends the wait above; a check
        // released that way would report while the app drains.
        if state.exiting() {
            return Err("Rust-Srec is exiting".to_string());
        }
        let backend = state.backend();
        if backend.is_none() {
            tracing::info!(
                "Built-in backend did not start; checking for updates over the system proxy"
            );
        }
        backend
    };

    rust_srec::backend::release_check_client(backend.as_deref())
        .await
        .map_err(|error| match backend {
            Some(_) => format!("Proxy route unavailable: {error}"),
            None => format!("Failed to initialize HTTP client: {error}"),
        })
}

pub(crate) async fn fetch_update_info(state: &HostState) -> Result<DesktopUpdateInfo, String> {
    let feed_url = update_feed_url()?;
    rust_srec::backend::install_rustls_provider();

    let current_version = env!("CARGO_PKG_VERSION");
    let client = update_check_client(state).await?;
    let is_custom_feed = feed_url != GITHUB_RELEASES_API_URL;
    let accept_header = if is_custom_feed {
        "application/json"
    } else {
        "application/vnd.github+json"
    };
    let source_label = if is_custom_feed {
        "Update feed"
    } else {
        "GitHub Releases API"
    };
    let response_label = if is_custom_feed {
        "update feed"
    } else {
        "GitHub releases"
    };

    let mut response = client
        .get(feed_url)
        .timeout(UPDATE_CHECK_TIMEOUT)
        .header(
            reqwest::header::USER_AGENT,
            format!("rust-srec-desktop/{current_version}"),
        )
        .header(reqwest::header::ACCEPT, accept_header)
        .send()
        .await
        .map_err(|error| format!("Failed to check for updates: {error}"))?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("{source_label} returned HTTP {}", status.as_u16()));
    }

    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("Failed to read {response_label} response: {error}"))?
    {
        if body.len().saturating_add(chunk.len()) > MAX_RELEASES_RESPONSE_BYTES {
            return Err(format!(
                "{source_label} response exceeded {} bytes",
                MAX_RELEASES_RESPONSE_BYTES
            ));
        }
        body.extend_from_slice(&chunk);
    }

    let info = parse_update_feed_response(&body, current_version, license_updates_until(state))?;
    state.set_last_update_check(UpdateCheck::now(info.clone()));
    Ok(info)
}

/// A successful update check.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateCheck {
    /// In milliseconds.
    checked_at: u64,
    info: DesktopUpdateInfo,
}

impl UpdateCheck {
    fn now(info: DesktopUpdateInfo) -> Self {
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            checked_at: u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX),
            info,
        }
    }
}

/// The outcome of an update check that the page did not ask for.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateNotice {
    /// The release, when there is a newer one.
    info: Option<DesktopUpdateInfo>,
    /// What to show while the window is hidden.
    notification: Option<DesktopNotification>,
}

/// Look for an update once after the start and announce a new one, unless the
/// user turned this off or skipped that version.
pub(crate) async fn announce_startup_update(state: Arc<HostState>) {
    tokio::select! {
        () = tokio::time::sleep(STARTUP_CHECK_DELAY) => {}
        () = state.init_cancel.cancelled() => return,
    }
    let settings = state.desktop_settings();
    if !settings.check_updates_on_startup {
        return;
    }
    if is_offline_mode() {
        tracing::info!("Skipping the update check at startup because offline mode is enabled");
        return;
    }
    match fetch_update_info(&state).await {
        Ok(info) => {
            if should_notify_startup_update(&info, settings.skipped_update_version.as_deref()) {
                let notification = state
                    .desktop_notifications()
                    .enabled
                    .then(|| update_available_notification(&info, state.active_locale()));
                state.emit(&Event::UpdateAvailable(UpdateNotice {
                    info: Some(info),
                    notification,
                }));
            }
        }
        Err(error) => tracing::debug!(error, "Update check at startup failed"),
    }
}

/// Look for an update because the user asked from the tray, where every outcome
/// needs a text of its own.
pub(crate) async fn check_from_tray(state: &HostState) -> UpdateNotice {
    let checked = fetch_update_info(state).await;
    let locale = state.active_locale();
    let (info, notification) = match checked {
        Ok(info) if info.update_available => {
            let notification = update_available_notification(&info, locale);
            (Some(info), notification)
        }
        Ok(info) => (
            None,
            DesktopNotification::new(
                APP_DISPLAY_NAME,
                t_str_in!(
                    locale,
                    "notifications.up_to_date_body",
                    current = info.current_version.as_str()
                ),
            ),
        ),
        Err(error) => (
            None,
            DesktopNotification::new(
                t_str_in!(locale, "notifications.update_check_failed_title"),
                error,
            ),
        ),
    };
    UpdateNotice {
        info,
        notification: Some(notification),
    }
}

pub(crate) async fn skip_update_version(
    state: &HostState,
    version: Option<String>,
) -> Result<DesktopSettings, String> {
    let normalized = version
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let _write_guard = state.settings_write_lock.lock().await;
    let mut settings = state.desktop_settings();
    settings.skipped_update_version = normalized;

    state.commit_desktop_settings(&settings).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag_name: &str, draft: bool, prerelease: bool) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag_name.to_string(),
            html_url: format!("https://github.com/hua0512/rust-srec/releases/tag/{tag_name}"),
            draft,
            prerelease,
            published_at: Some("2026-10-01T00:00:00Z".to_string()),
            body: Some(format!("Notes for {tag_name}")),
        }
    }

    #[test]
    fn compares_versions_and_offers_stable_release_to_prerelease_users() {
        assert!(is_newer_version("0.8.0", "0.8.1"));
        assert!(is_newer_version("0.8.0", "0.10.0"));
        assert!(!is_newer_version("0.8.0", "0.8.0"));
        assert!(!is_newer_version("0.9.0", "0.8.5"));
        assert!(!is_newer_version("0.8.0", "0.9.0-beta.1"));

        assert!(is_newer_version("0.9.0-rc.1", "0.9.0"));
        assert!(is_newer_version("0.9.0-rc.1", "0.9.1"));
        assert!(!is_newer_version("0.9.0-rc.1", "0.8.5"));
    }

    #[test]
    fn selects_highest_stable_rust_srec_release_ignoring_noise() {
        let releases = vec![
            release("mesio-v2.0.0", false, false),
            release("rust-srec-v0.11.0", true, false),
            release("rust-srec-v0.10.0-rc.1", false, true),
            release("rust-srec-v0.8.5", false, false),
            release("rust-srec-v0.9.2", false, false),
            release("rust-srec-v0.9.1", false, false),
        ];

        let selected = select_latest_release(&releases, "0.8.0").expect("should pick release");
        assert_eq!(selected.current_version, "0.8.0");
        assert_eq!(selected.latest_version, "0.9.2");
        assert!(selected.update_available);
        assert_eq!(
            selected.release_url,
            "https://github.com/hua0512/rust-srec/releases/tag/rust-srec-v0.9.2"
        );

        let up_to_date = select_latest_release(&releases, "0.9.2").expect("should pick release");
        assert!(!up_to_date.update_available);
    }

    #[test]
    fn resolves_custom_feed_url_and_rejects_invalid_non_empty_urls() {
        assert_eq!(resolve_update_feed_url(None), Ok(GITHUB_RELEASES_API_URL));
        assert_eq!(
            resolve_update_feed_url(Some("")),
            Ok(GITHUB_RELEASES_API_URL)
        );
        assert_eq!(
            resolve_update_feed_url(Some("   \t\n ")),
            Ok(GITHUB_RELEASES_API_URL)
        );
        assert_eq!(
            resolve_update_feed_url(Some("  https://updates.srec.rs/desktop/latest.json  ")),
            Ok("https://updates.srec.rs/desktop/latest.json")
        );

        for invalid in [
            "http://updates.srec.rs/desktop/latest.json",
            "https://user:secret@updates.srec.rs/desktop/latest.json",
            "https://updates.srec.rs/desktop/latest feed.json",
            "https://updates.srec.rs/desktop/\nlatest.json",
            "https://",
        ] {
            assert!(
                resolve_update_feed_url(Some(invalid)).is_err(),
                "expected invalid feed URL {invalid:?} to fail instead of falling back"
            );
        }
    }

    #[test]
    fn parses_compact_update_feed_with_bom_and_truncates_long_notes() {
        let long_notes = "更新内容。".repeat(120);
        let payload = serde_json::json!({
            "version": "0.9.0",
            "build_date": 1796256000_i64,
            "published_at": "2026-12-03T12:00:00Z",
            "notes_excerpt": long_notes,
            "release_url": "https://updates.srec.rs/releases/0.9.0",
        });
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(&serde_json::to_vec(&payload).expect("serialize compact feed"));

        let info = parse_update_feed_response(&bytes, "0.8.5", None).expect("valid compact feed");
        assert_eq!(info.current_version, "0.8.5");
        assert_eq!(info.latest_version, "0.9.0");
        assert!(info.update_available);
        assert_eq!(info.release_url, "https://updates.srec.rs/releases/0.9.0");
        assert_eq!(info.published_at.as_deref(), Some("2026-12-03T12:00:00Z"));
        assert_eq!(info.build_date, Some(1796256000));
        assert_eq!(info.covered_by_license, None);

        let notes = info.notes_excerpt.as_deref().expect("truncated notes");
        assert!(notes.ends_with("..."));
        assert!(notes.chars().count() <= MAX_NOTES_EXCERPT_CHARS);

        let serialized = serde_json::to_value(&info).expect("serialize update info");
        assert_eq!(
            serialized.get("buildDate"),
            Some(&serde_json::json!(1796256000))
        );
        assert!(serialized.get("coveredByLicense").is_none());
    }

    #[test]
    fn rejects_compact_feed_with_invalid_url_version_or_build_date() {
        for bad_url in [
            "http://updates.srec.rs/releases/0.9.0",
            "javascript:alert(1)",
            "https://",
            "   ",
            "https://updates.srec.rs/releases/0.9.0 extra",
            "https://updates.srec.rs/releases/\n0.9.0",
            "https://user:pass@updates.srec.rs/releases/0.9.0",
        ] {
            let payload = serde_json::json!({
                "version": "0.9.0",
                "release_url": bad_url,
            });
            let bytes = serde_json::to_vec(&payload).expect("serialize payload");
            assert!(
                parse_update_feed_response(&bytes, "0.8.0", None).is_err(),
                "expected invalid release_url {bad_url:?} to fail"
            );
        }

        for bad_version in ["0.9.0-rc.1", "0.9.0-beta.2", "v0.9.0", "0.9", "invalid"] {
            let payload = serde_json::json!({
                "version": bad_version,
                "release_url": "https://updates.srec.rs/releases/0.9.0",
            });
            let bytes = serde_json::to_vec(&payload).expect("serialize payload");
            assert!(
                parse_update_feed_response(&bytes, "0.8.0", None).is_err(),
                "expected invalid/unstable version {bad_version:?} to fail"
            );
        }

        for bad_build_date in [0_i64, -1_i64, i64::MAX] {
            let payload = serde_json::json!({
                "version": "0.9.0",
                "build_date": bad_build_date,
                "release_url": "https://updates.srec.rs/releases/0.9.0",
            });
            let bytes = serde_json::to_vec(&payload).expect("serialize payload");
            assert!(
                parse_update_feed_response(&bytes, "0.8.0", Some(1796256000)).is_err(),
                "expected out-of-range build_date {bad_build_date} to fail"
            );
        }

        assert!(parse_update_feed_response(b"\"unexpected\"", "0.8.0", None).is_err());
    }

    #[test]
    fn parses_github_releases_array_preserving_default_behavior() {
        let payload = serde_json::json!([
            {
                "tag_name": "mesio-v2.0.0",
                "html_url": "https://github.com/hua0512/rust-srec/releases/tag/mesio-v2.0.0",
                "draft": false,
                "prerelease": false
            },
            {
                "tag_name": "rust-srec-v0.10.0-rc.1",
                "html_url": "https://github.com/hua0512/rust-srec/releases/tag/rust-srec-v0.10.0-rc.1",
                "draft": false,
                "prerelease": true
            },
            {
                "tag_name": "rust-srec-v0.9.2",
                "html_url": "https://github.com/hua0512/rust-srec/releases/tag/rust-srec-v0.9.2",
                "draft": false,
                "prerelease": false,
                "published_at": "2026-10-01T00:00:00Z",
                "body": "Release notes"
            }
        ]);
        let bytes = serde_json::to_vec(&payload).expect("serialize github releases");

        let info = parse_update_feed_response(&bytes, "0.8.0", Some(1796256000))
            .expect("valid github releases array");
        assert_eq!(info.latest_version, "0.9.2");
        assert!(info.update_available);
        assert_eq!(info.build_date, None);
        assert_eq!(info.covered_by_license, None);

        let serialized = serde_json::to_value(&info).expect("serialize update info");
        assert!(serialized.get("buildDate").is_none());
        assert!(serialized.get("coveredByLicense").is_none());
    }

    #[test]
    fn evaluates_license_coverage_startup_suppression_and_notification_copy() {
        let payload = serde_json::to_vec(&serde_json::json!({
            "version": "0.9.0",
            "build_date": 1796256000_i64,
            "release_url": "https://updates.srec.rs/releases/0.9.0",
        }))
        .expect("serialize compact feed");

        let covered_before =
            parse_update_feed_response(&payload, "0.8.0", Some(1796256001)).expect("covered");
        assert_eq!(covered_before.covered_by_license, Some(true));
        assert!(should_notify_startup_update(&covered_before, None));

        let covered_exact =
            parse_update_feed_response(&payload, "0.8.0", Some(1796256000)).expect("inclusive");
        assert_eq!(covered_exact.covered_by_license, Some(true));
        assert!(should_notify_startup_update(&covered_exact, None));

        let uncovered =
            parse_update_feed_response(&payload, "0.8.0", Some(1796255999)).expect("uncovered");
        assert_eq!(uncovered.covered_by_license, Some(false));
        assert!(!should_notify_startup_update(&uncovered, None));

        let oss_default = parse_update_feed_response(&payload, "0.8.0", None).expect("oss");
        assert_eq!(oss_default.covered_by_license, None);
        assert!(should_notify_startup_update(&oss_default, None));
        assert!(!should_notify_startup_update(&oss_default, Some("0.9.0")));

        for locale in [DesktopLocale::En, DesktopLocale::ZhCn] {
            let DesktopNotification { title, body, .. } =
                update_available_notification(&uncovered, locale);
            assert!(!title.is_empty());
            assert!(body.contains("0.9.0"), "{locale:?} body: {body}");
            assert!(body.contains("0.8.0"), "{locale:?} body: {body}");
            assert!(!body.contains("%{"), "uninterpolated placeholder in {body}");
        }

        assert_eq!(is_covered_by_license(None, Some(1796256000)), None);
        assert_eq!(is_covered_by_license(Some(1796256000), None), None);

        assert!(is_truthy_env_value(Some("1")));
        assert!(!is_truthy_env_value(Some("0")));
    }
}
