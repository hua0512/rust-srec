use std::sync::{Arc, LazyLock};

use parking_lot::RwLock;
use regex::Regex;
use reqwest::Client;

use super::batch_status::BatchStatusProbe;
use super::error::ExtractorError;
use super::platform_extractor::PlatformExtractor;
use super::streamlink_extractor::StreamlinkExtractor;
use crate::danmaku::DanmuProxy;
use crate::extractor::platforms::bigo::native::{RoomLookup, Route};
use crate::extractor::platforms::{
    self, acfun::Acfun, bigo::Bigo, bilibili::Bilibili, douyin::Douyin, douyu::Douyu, huya::Huya,
    pandatv::PandaTV, picarto::Picarto, redbook::RedBook, soop::Soop, tiktok::TikTok,
    twitcasting::Twitcasting, twitch::Twitch, weibo::Weibo,
};
use crate::media::PlatformMetadata;
use crate::proxy::ProxyTarget;

/// Which extractor resolves a stream URL.
///
/// [`Self::Auto`] dispatches on the URL regex registry and falls through to
/// [`StreamlinkExtractor`] only when no built-in platform claims the URL.
/// [`Self::Streamlink`] forces the CLI extractor even for a URL a built-in platform would
/// otherwise handle, which is the escape hatch when a native extractor breaks upstream.
///
/// This is independent of the download engine: the extractor resolves the stream URL, the engine
/// downloads it. Selecting the streamlink *engine* leaves extraction with the native extractor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtractorSelection {
    #[default]
    Auto,
    Streamlink,
}

impl ExtractorSelection {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Streamlink => "streamlink",
        }
    }
}

impl std::str::FromStr for ExtractorSelection {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "streamlink" => Ok(Self::Streamlink),
            _ => Err(format!("Unknown extractor: {s}")),
        }
    }
}

impl std::fmt::Display for ExtractorSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

static REDBOOK_PROFILE_URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:(?:https?://)?(?:www\.)?(?:xiaohongshu|rednote)\.com)/user/profile/").unwrap()
});

/// Builds a platform's extractor from the stream URL, HTTP client, cookies and platform extras.
#[doc(hidden)]
pub type ExtractorConstructor =
    fn(String, Client, Option<String>, Option<serde_json::Value>) -> Box<dyn PlatformExtractor>;

/// What a built-in platform is called and where it is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformInfo {
    /// The name [`platform_name_for_url`] reports, matched case-insensitively against stored
    /// platform configuration names.
    pub name: &'static str,
    /// The home page of the platform's site.
    pub homepage: &'static str,
    /// The common stream URLs, to show to people: without a scheme, and with placeholders in
    /// braces. The extractor can accept more hosts and paths than these.
    pub url_patterns: &'static [&'static str],
}

struct PlatformEntry {
    info: PlatformInfo,
    regex: &'static LazyLock<Regex>,
    constructor: ExtractorConstructor,
    /// What [`batch_probe_for_url`] returns for the platform's URLs.
    batch_probe: Option<&'static dyn BatchStatusProbe>,
}

/// One `name: REGEX => constructor; home: URL, urls: [PATTERN, ...]` entry per platform, with
/// `; batch: PROBE` for a platform that has a batch status probe.
macro_rules! platform_registry {
    (@batch_probe) => { None };
    (@batch_probe $probe:path) => { Some(&$probe as &'static dyn BatchStatusProbe) };
    ( $(
        $name:literal: $regex:path => $builder:path;
        home: $homepage:literal, urls: [$($url:literal),+ $(,)?]
        $(; batch: $probe:path)?
    ),+ $(,)? ) => {
        &[
            $(
                PlatformEntry {
                    info: PlatformInfo {
                        name: $name,
                        homepage: $homepage,
                        url_patterns: &[$($url),+],
                    },
                    regex: &$regex,
                    constructor: |url, client, cookies, extras| {
                        Box::new($builder(url, client, cookies, extras))
                            as Box<dyn PlatformExtractor>
                    },
                    batch_probe: platform_registry!(@batch_probe $($probe)?),
                },
            )+
        ]
    };
}

// The first matching entry wins. The Bilibili and Acfun regexes are unanchored, so they also match
// another platform's URL that embeds a link of theirs (in a query string, say); the platforms whose
// URLs can carry one are listed before them so such a URL keeps its own platform and extractor.
static PLATFORMS: &[PlatformEntry] = platform_registry![
    "Huya": platforms::huya::URL_REGEX => Huya::new;
        home: "https://www.huya.com", urls: ["huya.com/{room_id}"],
    "Douyin": platforms::douyin::URL_REGEX => Douyin::new;
        home: "https://live.douyin.com", urls: ["live.douyin.com/{room_id}"],
    "Douyu": platforms::douyu::URL_REGEX => Douyu::new;
        home: "https://www.douyu.com", urls: ["douyu.com/{room_id}"],
    "PandaTV": platforms::pandatv::URL_REGEX => PandaTV::new;
        home: "https://www.pandalive.co.kr", urls: ["pandalive.co.kr/play/{user_id}"],
    "Weibo": platforms::weibo::URL_REGEX => Weibo::new;
        home: "https://weibo.com", urls: [
            "weibo.com/u/{user_id}",
            "m.weibo.cn/u/{user_id}",
            "weibo.com/l/wblive/p/show/{live_id}",
        ],
    "Twitch": platforms::twitch::URL_REGEX => Twitch::new;
        home: "https://www.twitch.tv", urls: ["twitch.tv/{channel_name}"];
        batch: platforms::twitch::BATCH_PROBE,
    "RedBook": platforms::redbook::URL_REGEX => RedBook::new;
        home: "https://www.xiaohongshu.com", urls: [
            "xhslink.com/{m,o,a,n}/{share_id}",
            "xhslink.cn/{m,o,a,n}/{share_id}",
            "xiaohongshu.com/livestream/{room_id}",
            "rednote.com/livestream/{room_id}",
        ],
    "Bilibili": platforms::bilibili::URL_REGEX => Bilibili::new;
        home: "https://live.bilibili.com", urls: ["live.bilibili.com/{room_id}"];
        batch: platforms::bilibili::BATCH_PROBE,
    "Picarto": platforms::picarto::URL_REGEX => Picarto::new;
        home: "https://picarto.tv", urls: ["picarto.tv/{channel_name}"],
    "TikTok": platforms::tiktok::URL_REGEX => TikTok::new;
        home: "https://www.tiktok.com", urls: ["tiktok.com/@{username}/live"],
    "Twitcasting": platforms::twitcasting::URL_REGEX => Twitcasting::new;
        home: "https://twitcasting.tv", urls: ["twitcasting.tv/{username}"],
    "Acfun": platforms::acfun::URL_REGEX => Acfun::new;
        home: "https://live.acfun.cn", urls: ["acfun.cn/live/{room_id}"],
    "SOOP": platforms::soop::URL_REGEX => Soop::new;
        home: "https://www.sooplive.co.kr", urls: ["play.sooplive.co.kr/{user_id}"],
    "Bigo": platforms::bigo::URL_REGEX => Bigo::new;
        home: "https://www.bigo.tv", urls: ["bigo.tv/{room_id}"];
        batch: platforms::bigo::BATCH_PROBE,
];

struct RegisteredPlatform {
    name: &'static str,
    regex: Regex,
    constructor: ExtractorConstructor,
    batch_probe: Option<&'static dyn BatchStatusProbe>,
}

static REGISTERED: RwLock<Vec<RegisteredPlatform>> = RwLock::new(Vec::new());

/// [`register_platform`] refused a name that a built-in or registered platform already uses.
#[doc(hidden)]
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("a platform named {0:?} already exists")]
pub struct DuplicatePlatformName(pub &'static str);

/// Adds a platform for the rest of the process, for tests that need an offline platform.
///
/// Registered platforms are consulted after every built-in one, so `regex` never takes a URL from
/// a built-in platform. Names are compared case-insensitively, as stored configuration names are.
/// `batch_probe` is what [`batch_probe_for_url`] returns for the platform's URLs.
#[doc(hidden)]
pub fn register_platform(
    name: &'static str,
    regex: Regex,
    constructor: ExtractorConstructor,
    batch_probe: Option<&'static dyn BatchStatusProbe>,
) -> Result<(), DuplicatePlatformName> {
    let mut registered = REGISTERED.write();
    let taken = PLATFORMS
        .iter()
        .map(|platform| platform.info.name)
        .chain(registered.iter().map(|platform| platform.name))
        .any(|existing| existing.eq_ignore_ascii_case(name));
    if taken {
        return Err(DuplicatePlatformName(name));
    }
    registered.push(RegisteredPlatform {
        name,
        regex,
        constructor,
        batch_probe,
    });
    Ok(())
}

/// What [`find_platform`] knows about the platform that claims a URL.
struct PlatformMatch {
    name: &'static str,
    constructor: ExtractorConstructor,
    batch_probe: Option<&'static dyn BatchStatusProbe>,
}

/// The first platform whose URL regex matches: built-ins first, then registered ones.
fn find_platform(url: &str) -> Option<PlatformMatch> {
    if let Some(platform) = PLATFORMS
        .iter()
        .find(|platform| platform.regex.is_match(url))
    {
        return Some(PlatformMatch {
            name: platform.info.name,
            constructor: platform.constructor,
            batch_probe: platform.batch_probe,
        });
    }
    REGISTERED
        .read()
        .iter()
        .find(|platform| platform.regex.is_match(url))
        .map(|platform| PlatformMatch {
            name: platform.name,
            constructor: platform.constructor,
            batch_probe: platform.batch_probe,
        })
}

/// Every built-in platform, in the order their URLs are matched.
pub fn builtin_platforms() -> impl Iterator<Item = &'static PlatformInfo> {
    PLATFORMS.iter().map(|platform| &platform.info)
}

/// The name of the platform [`ExtractorFactory::create_extractor`] dispatches `url` to under
/// [`ExtractorSelection::Auto`], or `None` when no platform claims it.
///
/// The URL regexes are case-sensitive, so callers lowercase the host first.
pub fn platform_name_for_url(url: &str) -> Option<&'static str> {
    find_platform(url).map(|platform| platform.name)
}

/// The batch status probe of the platform [`platform_name_for_url`] names for `url`, or `None`
/// when that platform has none.
///
/// Each platform has at most one probe, so URLs with the same platform name can share a batch
/// call. The probe answers only for the platform's built-in extractor; a streamer forced to
/// [`ExtractorSelection::Streamlink`] is checked by a different extractor.
pub fn batch_probe_for_url(url: &str) -> Option<&'static dyn BatchStatusProbe> {
    find_platform(url)?.batch_probe
}

/// A factory for creating platform-specific extractors.
#[derive(Clone)]
pub struct ExtractorFactory {
    client: Client,
    proxy: ProxyTarget,
    /// How Bigo's native connections reach BIGO, when the caller gave a
    /// tunnel.
    native_route: Option<Route>,
    /// Shared Linkd session reused for Bigo room lookups when attached.
    bigo_lookup: Option<Arc<dyn RoomLookup>>,
    /// Whether the caller can natively decrypt platform-managed DRM streams
    /// (e.g. Mesio CENC recording with a dynamic `KeyProvider`).
    drm_recording: bool,
    /// Fresh verified platform identity metadata for the URL being extracted.
    platform_metadata: Option<PlatformMetadata>,
}

impl ExtractorFactory {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            proxy: ProxyTarget::System,
            native_route: None,
            bigo_lookup: None,
            drm_recording: false,
            platform_metadata: None,
        }
    }

    /// The path `client` uses, for extractors that make requests from another
    /// process (Streamlink), which the client's proxy does not reach. Without
    /// one the environment decides, as it does for a client without a proxy.
    pub fn with_proxy(mut self, proxy: ProxyTarget) -> Self {
        self.proxy = proxy;
        self
    }

    /// The tunnel raw TCP connections take on the client's route (`None`
    /// connects directly). Bigo offers its native stream, which only the
    /// mesio engine records, and looks rooms up only when given one.
    pub fn with_tunnel(mut self, tunnel: Option<DanmuProxy>) -> Self {
        self.native_route = Some(Route::new(self.client.clone(), tunnel));
        self
    }

    /// Reuses an existing signed-in Linkd session (such as the live
    /// notification listener) for Bigo native room lookups on matching routes.
    pub fn with_bigo_lookup(mut self, lookup: Arc<dyn RoomLookup>) -> Self {
        self.bigo_lookup = Some(lookup);
        self
    }

    /// Advertise that the caller can record platform-managed DRM streams
    /// natively (disabled by default so browser playback / parse callers do
    /// not receive encrypted streams they cannot decrypt).
    pub fn with_drm_recording(mut self, enabled: bool) -> Self {
        self.drm_recording = enabled;
        self
    }

    /// Supply fresh verified platform identity metadata for the URL being
    /// extracted.
    pub fn with_platform_metadata(mut self, metadata: Option<PlatformMetadata>) -> Self {
        self.platform_metadata = metadata;
        self
    }

    fn streamlink(
        &self,
        url: &str,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Result<Box<dyn PlatformExtractor>, ExtractorError> {
        StreamlinkExtractor::new(url.to_string(), self.client.clone(), cookies, extras)
            .map(|extractor| {
                Box::new(extractor.with_proxy(self.proxy.clone())) as Box<dyn PlatformExtractor>
            })
            .or(Err(ExtractorError::UnsupportedExtractor))
    }

    pub fn create_extractor(
        &self,
        url: &str,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
        selection: ExtractorSelection,
    ) -> Result<Box<dyn PlatformExtractor>, ExtractorError> {
        // Checked before the RedBook guard below: that guard steers users toward share links for
        // the native RedBook extractor, which is moot once streamlink is doing the extraction.
        if selection == ExtractorSelection::Streamlink {
            return self.streamlink(url, cookies, extras);
        }

        if let Some(PlatformMatch {
            name, constructor, ..
        }) = find_platform(url)
        {
            let mut extractor = if name == "Bigo"
                && let Some(route) = &self.native_route
            {
                let mut route = route.clone();
                if let Some(lookup) = &self.bigo_lookup {
                    route = route.with_lookup(lookup.clone());
                }
                Box::new(
                    Bigo::new(url.to_string(), self.client.clone(), cookies, extras)
                        .with_native_route(route),
                ) as Box<dyn PlatformExtractor>
            } else if name == "Bilibili" && self.drm_recording {
                Box::new(
                    Bilibili::new(url.to_string(), self.client.clone(), cookies, extras)
                        .with_drm_recording(true),
                ) as Box<dyn PlatformExtractor>
            } else {
                constructor(url.to_string(), self.client.clone(), cookies, extras)
            };
            extractor.set_proxy(self.proxy.clone());
            extractor.set_platform_metadata(self.platform_metadata.clone());
            return Ok(extractor);
        }

        if REDBOOK_PROFILE_URL_REGEX.is_match(url) {
            return Err(ExtractorError::ValidationError(
                "RedBook profile URLs require Premium; use xhslink.com share links or livestream URLs"
                    .to_string(),
            ));
        }

        // Automatic fallback: try Streamlink for anything not covered by built-in extractors.
        // If Streamlink isn't available or can't handle the URL, preserve the legacy behavior.
        self.streamlink(url, cookies, extras)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::default::default_client;

    #[test]
    fn profile_urls_fail_before_streamlink_fallback() {
        let factory = ExtractorFactory::new(default_client());
        for url in [
            "https://www.xiaohongshu.com/user/profile/6260c44f0000000010006079",
            "HTTPS://WWW.XIAOHONGSHU.COM/user/profile/6260c44f0000000010006079",
            "https://www.rednote.com/user/profile/6260c44f0000000010006079",
        ] {
            let err = factory
                .create_extractor(url, None, None, ExtractorSelection::Auto)
                .err()
                .expect("expected error");

            assert!(matches!(err, ExtractorError::ValidationError(_)), "{url}");
        }
    }

    /// Forcing streamlink bypasses the registry, which is the whole point of the setting: it is
    /// the only recourse when a native extractor breaks upstream.
    ///
    /// Skipped when the `streamlink` CLI is absent, since `StreamlinkExtractor::new` probes for it.
    #[test]
    fn streamlink_selection_overrides_the_builtin_platform() {
        if !StreamlinkExtractor::is_available() {
            return;
        }

        let factory = ExtractorFactory::new(default_client());
        let extractor = factory
            .create_extractor(
                "https://www.twitch.tv/someone",
                None,
                None,
                ExtractorSelection::Streamlink,
            )
            .expect("streamlink is available");

        assert_eq!(extractor.get_extractor().platform_name, "Streamlink");
    }

    #[test]
    fn builtin_platforms_accept_the_url_patterns_they_advertise() {
        let placeholder = Regex::new(r"\{\w+\}").unwrap();
        for platform in builtin_platforms() {
            for pattern in platform.url_patterns {
                let url = pattern
                    .replace("{m,o,a,n}", "m")
                    .replace("{live_id}", "1022:123456");
                let url = placeholder.replace_all(&url, "123456");
                assert_eq!(
                    platform_name_for_url(&format!("https://{url}")),
                    Some(platform.name),
                    "{pattern}"
                );
            }
        }
    }

    #[test]
    fn registered_platforms_are_matched_after_the_builtins() {
        use crate::extractor::platform_extractor::Extractor;
        use crate::media::MediaInfo;

        struct Registered(Extractor);

        #[async_trait::async_trait]
        impl PlatformExtractor for Registered {
            fn get_extractor(&self) -> &Extractor {
                &self.0
            }

            async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
                Err(ExtractorError::NoStreamsFound)
            }

            fn set_proxy(&mut self, proxy: ProxyTarget) {
                if matches!(proxy, ProxyTarget::Direct) {
                    self.0.add_param("proxy", "direct");
                }
            }

            fn set_platform_metadata(&mut self, metadata: Option<PlatformMetadata>) {
                if let Some(id) = metadata
                    .as_ref()
                    .and_then(|meta| meta.data.get("id"))
                    .and_then(|v| v.as_str())
                {
                    self.0.add_param("meta_id", id);
                }
            }
        }

        let constructor: ExtractorConstructor =
            |url, client, _, _| Box::new(Registered(Extractor::new("RegistryTest", url, client)));
        // Also claims Twitch URLs, which must stay with the built-in Twitch platform.
        let regex = Regex::new(r"^https://(?:registry-test\.invalid|www\.twitch\.tv)/").unwrap();
        register_platform("RegistryTest", regex, constructor, None).unwrap();

        let room = "https://registry-test.invalid/room";
        assert_eq!(platform_name_for_url(room), Some("RegistryTest"));
        let extractor = ExtractorFactory::new(default_client())
            .with_proxy(ProxyTarget::Direct)
            .with_platform_metadata(Some(PlatformMetadata {
                platform: "registrytest".to_owned(),
                schema_version: 1,
                data: serde_json::json!({"id": "abc"}),
            }))
            .create_extractor(room, None, None, ExtractorSelection::Auto)
            .expect("the registered platform claims the URL");
        assert_eq!(extractor.get_extractor().platform_name, "RegistryTest");
        assert_eq!(
            extractor.get_extractor().platform_params.get("proxy"),
            Some(&"direct".to_owned())
        );
        assert_eq!(
            extractor.get_extractor().platform_params.get("meta_id"),
            Some(&"abc".to_owned())
        );

        assert_eq!(
            platform_name_for_url("https://www.twitch.tv/someone"),
            Some("Twitch")
        );

        let other = Regex::new(r"^https://other\.invalid/").unwrap();
        for name in ["registrytest", "SOOP", "soop"] {
            assert_eq!(
                register_platform(name, other.clone(), constructor, None),
                Err(DuplicatePlatformName(name))
            );
        }
    }
}
