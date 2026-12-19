use std::sync::atomic::Ordering;

use tauri::{Emitter, Manager};

use crate::lifecycle::DesktopBackendState;
use crate::window_state::show_main_window;

/// Emitted to the `"main"` window when a `rust-srec://license?token=...` deep
/// link arrives. This event carries no payload; the main webview inspects and
/// clears the pending token through `"main"`-restricted commands below.
///
/// Note: `tauri-plugin-deep-link` also emits its own internal
/// `"deep-link://new-url"` event to local webviews; `capabilities/*.json`
/// intentionally omits `deep-link:*` IPC commands and all token handling runs
/// through these explicit confirmation commands.
pub(crate) const EVENT_LICENSE_DEEP_LINK_RECEIVED: &str = "rust-srec://license-deep-link-received";

pub(crate) const DEEP_LINK_SCHEME: &str = "rust-srec";
const LICENSE_HOST: &str = "license";
// Align with the frontend's 16 KiB license file cap (`MAX_LICENSE_FILE_BYTES`)
// so larger signed license tokens activate over `rust-srec://license`.
const MAX_LICENSE_TOKEN_LEN: usize = 16 * 1024;

/// Parse a `rust-srec://license?token=...` deep link and return the raw token.
///
/// Rejects other schemes, hosts, paths, credentials, ports, empty or oversized
/// tokens, duplicate `token` query parameters, and tokens containing whitespace
/// or non-graphic ASCII bytes. Never logs the raw URL or token.
pub(crate) fn parse_license_deep_link(raw_url: &str) -> Option<String> {
    let url = tauri::Url::parse(raw_url).ok()?;
    if !url.scheme().eq_ignore_ascii_case(DEEP_LINK_SCHEME) {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return None;
    }
    let host = url.host_str()?;
    if !host.eq_ignore_ascii_case(LICENSE_HOST) {
        return None;
    }
    if !matches!(url.path(), "" | "/") {
        return None;
    }

    let mut token: Option<String> = None;
    for (key, value) in url.query_pairs() {
        if key != "token" {
            continue;
        }
        if token.is_some() {
            return None;
        }
        let trimmed = value.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_LICENSE_TOKEN_LEN
            || !trimmed.bytes().all(|b| b.is_ascii_graphic())
        {
            return None;
        }
        token = Some(trimmed.to_string());
    }

    token
}

/// Extract the latest valid license activation token from a batch of deep-link URLs.
pub(crate) fn extract_license_token_from_urls<I, S>(urls: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut latest = None;
    for raw in urls {
        if let Some(token) = parse_license_deep_link(raw.as_ref()) {
            latest = Some(token);
        }
    }
    latest
}

/// Queue a license token received from a deep-link event, surface the main
/// window, and notify the main webview to prompt the user for confirmation.
pub(crate) fn handle_deep_link_urls(app: &tauri::AppHandle, urls: &[tauri::Url]) {
    let Some(token) = extract_license_token_from_urls(urls.iter().map(tauri::Url::as_str)) else {
        return;
    };

    log::info!("Received license activation deep link; waiting for user confirmation");

    if let Some(state) = app.try_state::<DesktopBackendState>() {
        state.set_pending_license_token(token);
        // Surface the window even if the app was launched minimized to tray.
        state.start_minimized_boot.store(false, Ordering::SeqCst);
    }

    if app.get_webview_window("main").is_some() {
        show_main_window(app);
        if let Err(error) = app.emit_to("main", EVENT_LICENSE_DEEP_LINK_RECEIVED, ()) {
            log::warn!(
                "Failed to notify main window of license deep link: {}",
                error
            );
        }
    }
}

/// Read a pending license token delivered by a deep link without clearing it,
/// so transient auth/network failures preserve the token until re-login.
///
/// Restricted to the `"main"` webview so auxiliary windows cannot read tokens.
#[tauri::command]
pub fn peek_pending_license_deep_link(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopBackendState>,
) -> Result<Option<String>, String> {
    if window.label() != "main" {
        return Err("License deep links may only be accessed by the main window".to_string());
    }
    Ok(state.peek_pending_license_token())
}

/// Clear the pending license token if it still matches `token`, leaving any
/// newer deep-link token intact for the next confirmation prompt.
///
/// Restricted to the `"main"` webview so auxiliary windows cannot clear tokens.
#[tauri::command]
pub fn clear_pending_license_deep_link(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopBackendState>,
    token: String,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("License deep links may only be cleared by the main window".to_string());
    }
    Ok(state.clear_pending_license_token(&token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_license_deep_link() {
        assert_eq!(
            parse_license_deep_link("rust-srec://license?token=rsl1.abc_123-XYZ.sig_456"),
            Some("rsl1.abc_123-XYZ.sig_456".to_string())
        );
        assert_eq!(
            parse_license_deep_link("RUST-SREC://LICENSE/?source=portal&token=abc%2Edef%2Eghi"),
            Some("abc.def.ghi".to_string())
        );
        // Tokens larger than 4 KiB (up to the 16 KiB cap) are accepted.
        let large_token = format!(
            "tok.{}.{}.{}",
            "p".repeat(300),
            "e".repeat(86),
            "q".repeat(4412)
        );
        assert!(large_token.len() > 4096);
        assert_eq!(
            parse_license_deep_link(&format!("rust-srec://license?token={large_token}")),
            Some(large_token)
        );
    }

    #[test]
    fn rejects_invalid_or_unexpected_uris() {
        assert_eq!(parse_license_deep_link("https://license?token=abc"), None);
        assert_eq!(
            parse_license_deep_link("rust-srec://settings?token=abc"),
            None
        );
        assert_eq!(
            parse_license_deep_link("rust-srec://license/extra?token=abc"),
            None
        );
        assert_eq!(
            parse_license_deep_link("rust-srec://user@license?token=abc"),
            None
        );
        assert_eq!(
            parse_license_deep_link("rust-srec://license:8080?token=abc"),
            None
        );
        assert_eq!(parse_license_deep_link("rust-srec://license?token="), None);
        assert_eq!(
            parse_license_deep_link("rust-srec://license?token=has%20space"),
            None
        );
        assert_eq!(
            parse_license_deep_link("rust-srec://license?token=line%0Abreak"),
            None
        );
        assert_eq!(
            parse_license_deep_link("rust-srec://license?token=first&token=second"),
            None
        );
        let oversized = format!(
            "rust-srec://license?token={}",
            "a".repeat(MAX_LICENSE_TOKEN_LEN + 1)
        );
        assert_eq!(parse_license_deep_link(&oversized), None);
    }

    #[test]
    fn extracts_last_valid_token_from_batch() {
        let token = extract_license_token_from_urls([
            "rust-srec://other?foo=bar",
            "rust-srec://license?token=first.token.sig",
            "rust-srec://license?token=second.token.sig",
            "https://example.com/ignored",
        ]);
        assert_eq!(token.as_deref(), Some("second.token.sig"));
    }
}
