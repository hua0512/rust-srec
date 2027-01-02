// HLS Playlist loading: initial playlist fetch, parsing, and variant
// selection. Live refresh lives in `engine::watcher::PlaylistWatcher`.

use crate::DownloadError;
use crate::downloader::ClientPool;
use crate::hls::config::{HlsConfig, HlsVariantSelectionPolicy};
use crate::hls::twitch_processor::{TwitchPlaylistProcessor, preprocess_twitch_playlist};
use crate::redact::Redacted;
use crate::session::{DownloadEvent, EventSink, ResourceId};
use hls::{MasterPlaylist, MediaPlaylist, Playlist, VariantStream, parse_playlist};
use std::borrow::Cow;
use std::sync::Arc;
use tracing::debug;
use url::Url;

#[derive(Debug, Clone)]
pub struct MediaPlaylistDetails {
    pub playlist: MediaPlaylist,
    pub url: String,
    pub base_url: String,
}

pub struct PlaylistEngine {
    clients: Arc<ClientPool>,
    config: Arc<HlsConfig>,
    events: Option<EventSink>,
}

impl PlaylistEngine {
    pub fn new(clients: Arc<ClientPool>, config: Arc<HlsConfig>) -> Self {
        Self {
            clients,
            config,
            events: None,
        }
    }

    pub fn with_events(mut self, events: Option<EventSink>) -> Self {
        self.events = events;
        self
    }

    /// Fetches the playlist at `playlist_url`, with the base URL its URIs
    /// resolve against.
    async fn load_playlist(&self, playlist_url: &Url) -> Result<(Playlist, String), DownloadError> {
        let resource = ResourceId::HlsPlaylist {
            url: Arc::from(playlist_url.as_str()),
        };
        emit_event(
            &self.events,
            DownloadEvent::ResourceStarted {
                resource: resource.clone(),
                display_url: Arc::from(Redacted(playlist_url).to_string()),
                content_length: None,
            },
        );
        // Startup is not retried here: a cooling server fails it at once,
        // and the requests that follow honour a cool-down this answer starts.
        let fetched = crate::http_util::fetch_bytes_capped(
            &self.clients,
            playlist_url,
            &self.config.base.params,
            self.config.playlist.initial_playlist_fetch_timeout,
            crate::http_util::MAX_HLS_PLAYLIST_BYTES,
            "initial playlist fetch",
            crate::http_util::AdmissionMode::Immediate,
            None,
            |size| DownloadError::Playlist {
                reason: format!(
                    "Initial playlist {} exceeds {} bytes (got at least {size} bytes)",
                    Redacted(playlist_url),
                    crate::http_util::MAX_HLS_PLAYLIST_BYTES,
                ),
            },
        )
        .await?;
        // Relative URIs resolve against the document actually served, which
        // differs from the requested URL after a redirect.
        let document_url = fetched.final_url;
        let playlist_bytes = fetched.bytes;
        emit_event(
            &self.events,
            DownloadEvent::ResourceFinished {
                resource,
                bytes: playlist_bytes.len() as u64,
            },
        );

        let playlist_bytes_to_parse: Cow<[u8]> =
            if TwitchPlaylistProcessor::is_twitch_playlist(playlist_url.as_str())
                || TwitchPlaylistProcessor::is_twitch_playlist(document_url.as_str())
            {
                let playlist_content = String::from_utf8_lossy(&playlist_bytes);
                Cow::Owned(preprocess_twitch_playlist(&playlist_content).into_bytes())
            } else {
                Cow::Borrowed(&playlist_bytes)
            };
        let base_url = document_base_url(&document_url).map_err(|e| DownloadError::Playlist {
            reason: format!("Failed to determine base URL: {e}"),
        })?;
        debug!(
            "Derived base URL from playlist: {} -> {}",
            Redacted(&document_url),
            crate::redact::redact_url_for_log(&base_url)
        );
        let playlist =
            parse_playlist(&playlist_bytes_to_parse).map_err(|e| DownloadError::Playlist {
                reason: format!("Failed to parse playlist: {e}"),
            })?;
        Ok((playlist, base_url))
    }

    /// Loads the media playlist to record from `url_str`, choosing a variant
    /// by the configured policy when it serves a master playlist. The variant's
    /// own playlist may have moved (see [`moved_playlist`]), which is followed
    /// once.
    pub async fn load_media_playlist(
        &self,
        url_str: &str,
    ) -> Result<MediaPlaylistDetails, DownloadError> {
        let mut url = Url::parse(url_str).map_err(|e| DownloadError::Playlist {
            reason: format!(
                "Invalid playlist URL {}: {e}",
                crate::redact::redact_url_str(url_str)
            ),
        })?;
        let (mut playlist, mut base_url) = self.load_playlist(&url).await?;
        if let Playlist::MasterPlaylist(master) = &playlist {
            let variant = select_variant(master, &self.config.playlist.variant_selection_policy)?;
            url = variant_url(&base_url, variant)?;
            debug!("Selected media playlist URL: {}", Redacted(&url));
            (playlist, base_url) = self.load_playlist(&url).await?;

            if let Playlist::MasterPlaylist(master) = &playlist
                && let Some(variant) = moved_playlist(master)
            {
                url = variant_url(&base_url, variant)?;
                debug!("Media playlist moved to {}", Redacted(&url));
                (playlist, base_url) = self.load_playlist(&url).await?;
            }
        }
        match playlist {
            Playlist::MediaPlaylist(playlist) => Ok(MediaPlaylistDetails {
                playlist,
                url: url.into(),
                base_url,
            }),
            Playlist::MasterPlaylist(_) => Err(DownloadError::Playlist {
                reason: format!("Expected media playlist, got master for {}", Redacted(&url)),
            }),
        }
    }
}

/// The variant of a master playlist served in place of a media playlist, if
/// it can only mean that the media playlist has moved: some CDNs hand a stream
/// to another server this way instead of with an HTTP redirect. With several
/// variants or separate renditions, nothing tells which one was meant.
pub(crate) fn moved_playlist(master: &MasterPlaylist) -> Option<&VariantStream> {
    let mut variants = master.variants.iter().filter(|variant| !variant.is_i_frame);
    let variant = variants.next()?;
    (variants.next().is_none() && master.alternatives.is_empty()).then_some(variant)
}

/// The URL of a variant listed in a master playlist with base URL `base_url`.
pub(crate) fn variant_url(base_url: &str, variant: &VariantStream) -> Result<Url, DownloadError> {
    Url::parse(base_url)
        .and_then(|base| base.join(&variant.uri))
        .map_err(|e| DownloadError::Playlist {
            reason: format!(
                "Could not resolve the variant URL {}: {e}",
                crate::redact::redact_url_str(&variant.uri)
            ),
        })
}

/// Choose the variant to record. I-frame-only entries
/// (`EXT-X-I-FRAME-STREAM-INF`) are trick-play playlists of keyframes, never a
/// recording target, so no policy considers them.
fn select_variant<'a>(
    master: &'a MasterPlaylist,
    policy: &HlsVariantSelectionPolicy,
) -> Result<&'a VariantStream, DownloadError> {
    let no_variant = |reason: String| DownloadError::Playlist { reason };
    let mut variants = master.variants.iter().filter(|v| !v.is_i_frame).peekable();
    if variants.peek().is_none() {
        return Err(no_variant("Master playlist has no variants".to_string()));
    }
    match policy {
        HlsVariantSelectionPolicy::HighestBitrate => variants
            .max_by_key(|v| v.bandwidth)
            .ok_or_else(|| no_variant("No variants for HighestBitrate".to_string())),
        HlsVariantSelectionPolicy::LowestBitrate => variants
            .min_by_key(|v| v.bandwidth)
            .ok_or_else(|| no_variant("No variants for LowestBitrate".to_string())),
        HlsVariantSelectionPolicy::ClosestToBitrate(target_bw) => variants
            .min_by_key(|v| v.bandwidth.abs_diff(*target_bw))
            .ok_or_else(|| no_variant(format!("No variants for ClosestToBitrate: {target_bw}"))),
        HlsVariantSelectionPolicy::AudioOnly => variants
            .find(|v| variant_media(v) == Some(VariantMedia::AudioOnly))
            .ok_or_else(|| no_variant("No AudioOnly variant".to_string())),
        HlsVariantSelectionPolicy::VideoOnly => variants
            .find(|v| variant_media(v) == Some(VariantMedia::VideoOnly))
            .ok_or_else(|| no_variant("No VideoOnly variant".to_string())),
        HlsVariantSelectionPolicy::MatchingResolution { width, height } => variants
            .find(|v| {
                v.resolution
                    .is_some_and(|r| r.width == *width && r.height == *height)
            })
            .ok_or_else(|| no_variant(format!("No variant for resolution {width}x{height}"))),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum VariantMedia {
    AudioOnly,
    VideoOnly,
    AudioAndVideo,
}

/// What a variant carries, from its CODECS attribute. RFC 8216 §4.3.4.2
/// requires CODECS to list every format in the variant and its renditions, so
/// the `AUDIO`/`VIDEO` group attributes (which only name alternate renditions)
/// cannot tell an audio-only variant from a muxed one. Twitch's audio-only
/// variant is also recognized by its `VIDEO="audio_only"` group when CODECS is
/// absent.
///
/// A codec this does not recognize could be audio or video, so it rules out
/// both "only" classifications rather than being ignored.
fn variant_media(variant: &VariantStream) -> Option<VariantMedia> {
    let Some(codecs) = variant.codecs.as_deref() else {
        return (variant.video.as_deref() == Some("audio_only")).then_some(VariantMedia::AudioOnly);
    };
    let (mut audio, mut video) = (false, false);
    for codec in codecs.split(',').map(str::trim).filter(|c| !c.is_empty()) {
        if crate::codecs::is_audio_codec(codec) {
            audio = true;
        } else if crate::codecs::is_video_codec(codec) {
            video = true;
        } else if crate::codecs::is_text_codec(codec) {
            // Subtitles and captions: neither audio nor video.
        } else {
            return None;
        }
    }
    match (audio, video) {
        (true, false) => Some(VariantMedia::AudioOnly),
        (false, true) => Some(VariantMedia::VideoOnly),
        (true, true) => Some(VariantMedia::AudioAndVideo),
        (false, false) => None,
    }
}

/// Base URL that relative URIs in the playlist served from `document_url`
/// resolve against (RFC 8216 §4.1: the playlist's own URI, after redirects).
pub(crate) fn document_base_url(document_url: &Url) -> Result<String, url::ParseError> {
    document_url.join(".").map(String::from)
}

fn emit_event(events: &Option<EventSink>, event: DownloadEvent) {
    if let Some(events) = events {
        events.emit(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn master(body: &str) -> MasterPlaylist {
        hls::parse_master_playlist(format!("#EXTM3U\n{body}").as_bytes())
            .expect("expected master playlist")
    }

    fn selected_uri(master: &MasterPlaylist, policy: HlsVariantSelectionPolicy) -> String {
        select_variant(master, &policy)
            .expect("a variant is selected")
            .uri
            .clone()
    }

    #[test]
    fn bitrate_policies_ignore_i_frame_only_playlists() {
        let master = master(
            "#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.64001f,mp4a.40.2\"\n\
             high.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=800000,CODECS=\"avc1.64001f,mp4a.40.2\"\n\
             low.m3u8\n\
             #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=90000,CODECS=\"avc1.64001f\",URI=\"iframe-low.m3u8\"\n\
             #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=9000000,CODECS=\"avc1.64001f\",URI=\"iframe-high.m3u8\"\n",
        );

        assert_eq!(
            selected_uri(&master, HlsVariantSelectionPolicy::LowestBitrate),
            "low.m3u8"
        );
        assert_eq!(
            selected_uri(&master, HlsVariantSelectionPolicy::HighestBitrate),
            "high.m3u8"
        );
        assert_eq!(
            selected_uri(
                &master,
                HlsVariantSelectionPolicy::ClosestToBitrate(100_000)
            ),
            "low.m3u8"
        );
    }

    #[test]
    fn audio_only_picks_the_variant_without_video_codecs() {
        // The muxed variant names an alternate-audio group; that does not make
        // it audio-only.
        let master = master(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"en\",URI=\"audio.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.64001f,mp4a.40.2\",AUDIO=\"aud\"\n\
             muxed.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=160000,CODECS=\"mp4a.40.2\"\n\
             audio-only.m3u8\n",
        );

        assert_eq!(
            selected_uri(&master, HlsVariantSelectionPolicy::AudioOnly),
            "audio-only.m3u8"
        );
    }

    #[test]
    fn twitch_style_variants_classify_audio_only_and_muxed() {
        let master = master(
            "#EXT-X-STREAM-INF:BANDWIDTH=6000000,CODECS=\"avc1.64002A,mp4a.40.2\",VIDEO=\"chunked\"\n\
             chunked.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=160000,VIDEO=\"audio_only\"\n\
             audio_only.m3u8\n",
        );

        assert_eq!(
            selected_uri(&master, HlsVariantSelectionPolicy::AudioOnly),
            "audio_only.m3u8"
        );
        // The muxed "chunked" variant carries audio, so it is not video-only.
        assert!(select_variant(&master, &HlsVariantSelectionPolicy::VideoOnly).is_err());
    }

    #[test]
    fn unknown_codecs_rule_out_only_classifications() {
        let master = master(
            "#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"xyz1.1,mp4a.40.2\"\n\
             unknown-plus-audio.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2000000,CODECS=\"avc1.64001f,xyz1.1\"\n\
             unknown-plus-video.m3u8\n",
        );

        assert!(select_variant(&master, &HlsVariantSelectionPolicy::AudioOnly).is_err());
        assert!(select_variant(&master, &HlsVariantSelectionPolicy::VideoOnly).is_err());
    }

    #[test]
    fn subtitle_codecs_do_not_prevent_audio_only() {
        let master = master(
            "#EXT-X-STREAM-INF:BANDWIDTH=170000,CODECS=\"mp4a.40.2,wvtt\"\n\
             audio-with-subs.m3u8\n",
        );

        assert_eq!(
            selected_uri(&master, HlsVariantSelectionPolicy::AudioOnly),
            "audio-with-subs.m3u8"
        );
    }

    #[test]
    fn video_only_picks_the_variant_without_audio_codecs() {
        let master = master(
            "#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.64001f,mp4a.40.2\"\n\
             muxed.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2800000,CODECS=\"hvc1.1.6.L93.B0\"\n\
             video-only.m3u8\n",
        );

        assert_eq!(
            selected_uri(&master, HlsVariantSelectionPolicy::VideoOnly),
            "video-only.m3u8"
        );
    }
}
