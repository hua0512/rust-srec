//! Bigo account session checks.
//!
//! The website calls `getUserInfo` on every page load. With a login it
//! answers `code: 0` and sets `nick_name`, `user_name` and `yyuid` again for
//! another fifteen days; once the login has lapsed it answers
//! [`SIGNED_OUT_CODE`], the same as for a visitor with no cookies.

use std::borrow::Cow;

use reqwest::Client;
use reqwest::header::{COOKIE, ORIGIN, REFERER, SET_COOKIE, USER_AGENT};
use serde::Deserialize;

use crate::extractor::default::DEFAULT_UA;
use crate::extractor::error::ExtractorError;
use crate::extractor::utils::merge_cookie_header_strs;

const USER_INFO_URL: &str = "https://ta.bigo.tv/official_website/usercenter/getUserInfo";
const SITE: &str = "https://www.bigo.tv";
/// The website reloads as a logged-out visitor on this code.
pub const SIGNED_OUT_CODE: i64 = 700001;
/// Web account error code for a banned BIGO account (`ACCOUNT_BANNED`).
pub const ACCOUNT_BANNED_CODE: i64 = 800024;
/// Web account error code for a deletion-frozen BIGO account
/// (`ACCOUNT_DELETE_FREEZE`).
pub const ACCOUNT_DELETE_FREEZE_CODE: i64 = 426;

/// Whether a set of cookies holds a Bigo login.
pub enum AccountSession {
    /// The login works; `cookies` are the request's cookies with the ones
    /// Bigo set again in the response.
    SignedIn {
        cookies: String,
    },
    SignedOut,
    /// BIGO reported the account banned (`800024`).
    Banned,
    /// BIGO reported the account frozen for deletion (`426`).
    Frozen,
}

impl std::fmt::Debug for AccountSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedIn { .. } => f
                .debug_struct("SignedIn")
                .field("cookies", &"[redacted]")
                .finish(),
            Self::SignedOut => f.write_str("SignedOut"),
            Self::Banned => f.write_str("Banned"),
            Self::Frozen => f.write_str("Frozen"),
        }
    }
}

#[derive(Deserialize)]
struct UserInfoResponse {
    code: i64,
}

fn strip_cookie_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("cookie:"))
    {
        trimmed[7..].trim()
    } else {
        trimmed
    }
}

fn valid_cookie_value(value: &str) -> bool {
    !value.trim_matches('"').is_empty() && value.bytes().all(|b| b.is_ascii_graphic() && b != b';')
}

fn extract_uniqid(raw: &str) -> Option<&str> {
    let stripped = strip_cookie_prefix(raw);
    if stripped.is_empty() {
        return None;
    }
    if !stripped.contains('=') && !stripped.contains(';') {
        return valid_cookie_value(stripped).then_some(stripped);
    }
    for pair in stripped.rsplit(';') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("uniqid") {
            let value = value.trim();
            if valid_cookie_value(value) {
                return Some(value);
            }
        }
    }
    None
}

/// Narrows a Bigo `Cookie` header to `uniqid=<value>` when a non-empty
/// `uniqid` cookie (or bare `uniqid` value) is present, matching what BIGO's
/// web APIs require without sending unrelated browser cookies. Falls back to
/// the trimmed header (without any leading `Cookie:` prefix) when `uniqid` is
/// absent so accounts that supplied only `tid`/`yyuid` keep working.
pub(super) fn auth_cookie_header(cookies: &str) -> Cow<'_, str> {
    let stripped = strip_cookie_prefix(cookies);
    if let Some(value) = extract_uniqid(stripped) {
        return Cow::Owned(format!("uniqid={value}"));
    }
    Cow::Borrowed(stripped)
}

/// Asks Bigo whether `cookies` hold a login.
pub async fn user_info(client: &Client, cookies: &str) -> Result<AccountSession, ExtractorError> {
    user_info_from_url(client, USER_INFO_URL, cookies).await
}

async fn user_info_from_url(
    client: &Client,
    url: &str,
    cookies: &str,
) -> Result<AccountSession, ExtractorError> {
    let cookie_header = auth_cookie_header(cookies);
    let mut request = client
        .get(url)
        .header(USER_AGENT, DEFAULT_UA)
        .header(ORIGIN, SITE)
        .header(REFERER, format!("{SITE}/"));
    if !cookie_header.is_empty() {
        request = request.header(COOKIE, cookie_header.as_ref());
    }
    let response = request.send().await?;
    let response = super::check_response(response)?;
    let renewed = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    let body = response.json::<UserInfoResponse>().await?;
    session_from(body.code, cookies, &renewed)
}

fn session_from(code: i64, cookies: &str, renewed: &str) -> Result<AccountSession, ExtractorError> {
    match code {
        0 => {
            let stripped = strip_cookie_prefix(cookies);
            let merge_base: Cow<'_, str> = if !stripped.contains('=') && !stripped.contains(';') {
                auth_cookie_header(stripped)
            } else {
                Cow::Borrowed(stripped)
            };
            let merged = merge_cookie_header_strs(merge_base.as_ref(), renewed);
            // When `uniqid` is present, it is the sole cookie sent on outgoing
            // requests. Keep the stored string verbatim unless `uniqid` itself
            // rotated, so cosmetic `Set-Cookie` responses (`nick_name`, `yyuid`)
            // do not bump the profile revision, bounce live notifications, or
            // clear an active rest tied to that revision.
            let next = if extract_uniqid(&merged).is_some()
                && auth_cookie_header(&merged) == auth_cookie_header(cookies)
            {
                cookies.to_owned()
            } else {
                merged
            };
            Ok(AccountSession::SignedIn { cookies: next })
        }
        SIGNED_OUT_CODE => Ok(AccountSession::SignedOut),
        ACCOUNT_BANNED_CODE => Ok(AccountSession::Banned),
        ACCOUNT_DELETE_FREEZE_CODE => Ok(AccountSession::Frozen),
        code => Err(ExtractorError::ValidationError(format!(
            "bigo getUserInfo answered code {code}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_cookie_header_handles_prefixes_bare_uniqid_and_fallbacks() {
        assert_eq!(auth_cookie_header("uniqid=u; tid=t; yyuid=1"), "uniqid=u");
        assert_eq!(auth_cookie_header("Cookie: uniqid=u; tid=t"), "uniqid=u");
        assert_eq!(
            auth_cookie_header("raw_uniqid_token"),
            "uniqid=raw_uniqid_token"
        );
        assert_eq!(auth_cookie_header("tid=t; yyuid=1"), "tid=t; yyuid=1");
        assert_eq!(
            auth_cookie_header("Cookie: tid=t; yyuid=1"),
            "tid=t; yyuid=1"
        );
        assert_eq!(
            auth_cookie_header(r#"uniqid=""; tid=t"#),
            r#"uniqid=""; tid=t"#
        );
        assert_eq!(auth_cookie_header("   "), "");
        // Multibyte UTF-8 whose byte offset 7 lands inside a character must not
        // panic or be misclassified as a bare `uniqid`.
        assert_eq!(auth_cookie_header("你好啊"), "你好啊");
    }

    #[test]
    fn session_from_keeps_stored_cookies_stable_when_uniqid_did_not_rotate() {
        let AccountSession::SignedIn { cookies } =
            session_from(0, "uniqid=u;tid=t", "nick_name=n; yyuid=1").unwrap()
        else {
            panic!("expected signed in");
        };
        assert_eq!(cookies, "uniqid=u;tid=t");

        let AccountSession::SignedIn { cookies } =
            session_from(0, "raw_uniqid", "nick_name=n; yyuid=1").unwrap()
        else {
            panic!("expected signed in");
        };
        assert_eq!(cookies, "raw_uniqid");

        let AccountSession::SignedIn { cookies } =
            session_from(0, "uniqid=old; tid=t", "uniqid=new; yyuid=1").unwrap()
        else {
            panic!("expected signed in");
        };
        assert_eq!(auth_cookie_header(&cookies), "uniqid=new");

        let AccountSession::SignedIn { cookies } =
            session_from(0, "tid=t; yyuid=1", "yyuid=2; nick_name=n").unwrap()
        else {
            panic!("expected signed in");
        };
        assert!(cookies.contains("yyuid=2"), "{cookies}");

        assert!(matches!(
            session_from(SIGNED_OUT_CODE, "uniqid=u", "").unwrap(),
            AccountSession::SignedOut
        ));
        assert!(matches!(
            session_from(ACCOUNT_BANNED_CODE, "uniqid=u", "").unwrap(),
            AccountSession::Banned
        ));
        assert!(matches!(
            session_from(ACCOUNT_DELETE_FREEZE_CODE, "uniqid=u", "").unwrap(),
            AccountSession::Frozen
        ));
    }

    #[tokio::test]
    async fn user_info_maps_http_412_to_rate_limited() {
        use std::time::Duration;

        use crate::extractor::default::default_client;
        use crate::extractor::test_support::{Reply, serve_in_order};

        let (url, _) = serve_in_order(vec![
            Reply::json("412 Precondition Failed", "{}").header("retry-after", "75"),
        ])
        .await;
        let error = user_info_from_url(&default_client(), &url, "uniqid=u")
            .await
            .unwrap_err();
        assert!(
            matches!(
                error,
                ExtractorError::RateLimited {
                    code: Some(ref code),
                    retry_after: Some(delay),
                } if code == "412" && delay == Duration::from_secs(75)
            ),
            "{error:?}"
        );
    }
}
