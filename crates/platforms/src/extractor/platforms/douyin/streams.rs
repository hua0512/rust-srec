//! Unified Douyin stream extraction across SDK `stream_data` (main and backup
//! lines with `sdk_params` metadata) and legacy pull URLs.

use std::borrow::Cow;

use rustc_hash::{FxHashMap, FxHashSet};
use tracing::debug;

use crate::extractor::error::ExtractorError;
use crate::media::formats::{MediaFormat, StreamFormat};
use crate::media::stream_info::StreamInfo;

use super::builder::Douyin;
use super::models::{
    DouyinQuality, DouyinSdkParams, DouyinSdkPullData, DouyinStreamDataMain,
    DouyinStreamDataParsed, DouyinStreamUrl, normalize_codec,
};

const UNKNOWN_QUALITY_PRIORITY: u32 = 90;
const AUDIO_ONLY_PRIORITY: u32 = 100;
/// Priority penalty for HLS streams served from `pull-cold-*` CDN hosts, which
/// frequently return HTTP 404 under on-demand transcoding while FLV works.
/// Fits inside the 10-point gap between quality tiers so both `main` (`+0`) and
/// `backup` (`+1`) FLV lines outrank cold HLS (`+5`/`+6`) within the same tier.
const COLD_HLS_PRIORITY_PENALTY: u32 = 5;
const COLD_CDN_HOST_PREFIX: &[u8] = b"pull-cold-";
/// Priority gap between distinct `double_screen` / primary perspectives.
const PERSPECTIVE_PRIORITY_STEP: u32 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamLine {
    Main,
    Backup,
}

impl StreamLine {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Backup => "backup",
        }
    }

    const fn priority_offset(self) -> u32 {
        match self {
            Self::Main => 0,
            Self::Backup => 1,
        }
    }
}

/// Base priority per Douyin `sdk_key` (lower is better; steps of 10 leave
/// `+1` headroom for `backup` so a quality tier's backup outranks lower tiers).
fn sdk_key_base_priority(sdk_key: &str) -> u32 {
    match sdk_key {
        "origin" => 0,
        "xuhd" => 10,
        "uhd" => 20,
        "fhd" => 30,
        "hdr" => 40,
        "hd" => 50,
        "sd" => 60,
        "ld" => 70,
        "md" => 80,
        "ao" => AUDIO_ONLY_PRIORITY,
        _ => UNKNOWN_QUALITY_PRIORITY,
    }
}

/// Fallback label when `options.qualities` hides an `sdk_key` or leaves `name` blank.
fn fallback_quality_name(sdk_key: &str) -> &str {
    match sdk_key {
        "origin" => "原画",
        "xuhd" => "蓝光帧彩",
        "uhd" => "蓝光",
        "fhd" => "HDR",
        "hdr" => "音画增强",
        "hd" => "超清",
        "sd" => "高清",
        "ld" => "标清",
        "md" => "流畅",
        "ao" => "仅音频",
        other => other,
    }
}

fn legacy_quality_priority(quality: &str) -> u32 {
    let key = quality.trim();
    if key.eq_ignore_ascii_case("ORIGION") || key.eq_ignore_ascii_case("ORIGIN") {
        0
    } else if key.eq_ignore_ascii_case("FULL_HD1") {
        20
    } else if key.eq_ignore_ascii_case("HD1") {
        50
    } else if key.eq_ignore_ascii_case("SD2") {
        60
    } else if key.eq_ignore_ascii_case("SD1") {
        70
    } else {
        UNKNOWN_QUALITY_PRIORITY
    }
}

fn format_rank(format: StreamFormat) -> u8 {
    match format {
        StreamFormat::Flv => 0,
        StreamFormat::Hls => 1,
        StreamFormat::Dash => 2,
        _ => 3,
    }
}

fn sort_streams(streams: &mut [StreamInfo]) {
    streams.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| format_rank(a.stream_format).cmp(&format_rank(b.stream_format)))
            .then_with(|| b.bitrate.cmp(&a.bitrate))
            .then_with(|| a.url.cmp(&b.url))
    });
}

/// Orchestrates extraction of all available streams for `stream_url`.
pub(super) fn extract_streams(
    config: &Douyin,
    stream_url: &DouyinStreamUrl,
) -> Result<Vec<StreamInfo>, ExtractorError> {
    let mut perspectives: Vec<(Option<&str>, &DouyinSdkPullData<'_>)> = Vec::new();

    if config.double_screen {
        let mut pull_entries: Vec<(&str, &DouyinSdkPullData<'_>)> = stream_url
            .pull_datas
            .data
            .iter()
            .filter(|(_, pd)| !pd.stream_data.data.is_empty())
            .map(|(key, pd)| (key.as_str(), pd))
            .collect();
        pull_entries.sort_unstable_by_key(|(a, _)| *a);
        for (camera, pd) in pull_entries {
            perspectives.push((Some(camera), pd));
        }
    }

    if let Some(sdk_pull_data) = stream_url
        .live_core_sdk_data
        .as_ref()
        .and_then(|sdk| sdk.pull_data.as_ref())
        .filter(|pd| !pd.stream_data.data.is_empty())
    {
        perspectives.push((None, sdk_pull_data));
    }

    if perspectives.len() == 1 {
        let (camera, pull_data) = perspectives[0];
        if camera.is_some() {
            debug!("Using double screen data");
        }
        let mut streams = extract_sdk_streams(
            config.force_origin_quality,
            &pull_data.stream_data,
            &pull_data.options.qualities,
            camera,
            0,
        );
        if !streams.is_empty() {
            sort_streams(&mut streams);
            return Ok(streams);
        }
    } else if perspectives.len() > 1 {
        debug!(
            perspectives = perspectives.len(),
            "Extracting multi-perspective Douyin streams"
        );
        let mut combined = Vec::new();
        let mut seen_urls: FxHashSet<String> = FxHashSet::default();
        let mut emitted_perspectives = 0u32;

        for (camera, pull_data) in perspectives {
            let offset = emitted_perspectives.saturating_mul(PERSPECTIVE_PRIORITY_STEP);
            let mut batch = extract_sdk_streams(
                config.force_origin_quality,
                &pull_data.stream_data,
                &pull_data.options.qualities,
                camera,
                offset,
            );
            // Deduplicate only across perspectives so intra-perspective quality aliases
            // match single-perspective behavior regardless of `FxHashMap` iteration order.
            batch.retain(|stream| !seen_urls.contains(&stream.url));
            if !batch.is_empty() {
                seen_urls.extend(batch.iter().map(|stream| stream.url.clone()));
                emitted_perspectives += 1;
                combined.extend(batch);
            }
        }

        if !combined.is_empty() {
            sort_streams(&mut combined);
            return Ok(combined);
        }
    }

    Ok(extract_legacy_streams(stream_url))
}

fn is_cold_cdn_url(url: &str) -> bool {
    let rest = if let Some((_, after)) = url.split_once("://") {
        after
    } else if let Some(after) = url.strip_prefix("//") {
        after
    } else {
        url
    };
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    host.as_bytes()
        .get(..COLD_CDN_HOST_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(COLD_CDN_HOST_PREFIX))
}

fn is_or4_stream_url(url: &str) -> bool {
    url.contains("_or4.")
}

fn strip_only_audio(url: &str) -> Cow<'_, str> {
    if let Some(stripped) = url.strip_suffix("?only_audio=1") {
        Cow::Borrowed(stripped)
    } else if url.contains("&only_audio=1") {
        Cow::Owned(url.replace("&only_audio=1", ""))
    } else if url.contains("?only_audio=1&") {
        Cow::Owned(url.replace("?only_audio=1&", "?"))
    } else {
        Cow::Borrowed(url)
    }
}

fn forced_origin_flv<'a>(
    is_origin: bool,
    origin_flv: &str,
    ao_flv: Option<&'a str>,
) -> Option<Cow<'a, str>> {
    if is_origin
        && !origin_flv.is_empty()
        && is_or4_stream_url(origin_flv)
        && let Some(ao_url) = ao_flv.filter(|u| !u.is_empty())
    {
        Some(strip_only_audio(ao_url))
    } else {
        None
    }
}

fn first_non_empty<'a>(candidates: &[Option<&'a str>]) -> &'a str {
    candidates
        .iter()
        .copied()
        .flatten()
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

fn build_extras(
    sdk_key: &str,
    line: StreamLine,
    resolution: &str,
    dr_type: &str,
    camera: Option<&str>,
) -> serde_json::Value {
    let mut map = serde_json::Map::with_capacity(5);
    map.insert(
        "resolution".to_owned(),
        serde_json::Value::String(resolution.to_owned()),
    );
    map.insert(
        "sdk_key".to_owned(),
        serde_json::Value::String(sdk_key.to_owned()),
    );
    map.insert(
        "line".to_owned(),
        serde_json::Value::String(line.as_str().to_owned()),
    );
    if !dr_type.is_empty() && !dr_type.eq_ignore_ascii_case("sdr") {
        map.insert(
            "dr_type".to_owned(),
            serde_json::Value::String(dr_type.to_owned()),
        );
    }
    if let Some(cam) = camera.filter(|c| !c.is_empty()) {
        map.insert(
            "camera".to_owned(),
            serde_json::Value::String(cam.to_owned()),
        );
    }
    serde_json::Value::Object(map)
}

struct QualityContext<'a> {
    sdk_key: &'a str,
    details: Option<&'a DouyinQuality<'a>>,
    base_priority: u32,
    camera: Option<&'a str>,
}

impl<'a> QualityContext<'a> {
    /// Emits FLV/HLS `StreamInfo` entries for one line (`main` or `backup`),
    /// returning the emitted `(flv, hls)` URLs for downstream duplicate suppression.
    fn push_line<'b>(
        &self,
        line: StreamLine,
        stream: &'b DouyinStreamDataMain,
        fallback_sdk_params: Option<&DouyinSdkParams>,
        flv_override: Option<&'b str>,
        dedup_urls: (&str, &str),
        streams: &mut Vec<StreamInfo>,
    ) -> (&'b str, &'b str) {
        let is_duplicate = |url: &str| url.is_empty() || url == dedup_urls.0 || url == dedup_urls.1;

        let flv_url = flv_override.unwrap_or(stream.flv.as_str());
        let flv_url = if is_duplicate(flv_url) { "" } else { flv_url };
        let hls_url = if is_duplicate(&stream.hls) {
            ""
        } else {
            stream.hls.as_str()
        };

        if flv_url.is_empty() && hls_url.is_empty() {
            return ("", "");
        }

        let quality_name = self
            .details
            .map(|d| d.name.as_ref())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| fallback_quality_name(self.sdk_key));

        let bitrate = [
            stream.sdk_params.v_bitrate,
            fallback_sdk_params.map_or(0, |p| p.v_bitrate),
            self.details.map_or(0, |d| d.v_bit_rate),
        ]
        .into_iter()
        .find(|&b| b > 0)
        .unwrap_or(0);

        let raw_codec = first_non_empty(&[
            Some(stream.sdk_params.v_codec.as_str()),
            fallback_sdk_params.map(|p| p.v_codec.as_str()),
            self.details.map(|d| d.v_codec.as_ref()),
        ]);
        let codec = normalize_codec(raw_codec);

        let fps = [
            stream.sdk_params.fps,
            fallback_sdk_params.map_or(0.0, |p| p.fps),
            self.details.map_or(0.0, |d| d.fps),
        ]
        .into_iter()
        .find(|&f| f > 0.0)
        .unwrap_or(0.0);

        let resolution = first_non_empty(&[
            Some(stream.sdk_params.resolution.as_str()),
            fallback_sdk_params.map(|p| p.resolution.as_str()),
            self.details.map(|d| d.resolution.as_ref()),
        ]);

        let dr_type = first_non_empty(&[
            Some(stream.sdk_params.dr_type.as_str()),
            fallback_sdk_params.map(|p| p.dr_type.as_str()),
        ]);

        let priority = self.base_priority.saturating_add(line.priority_offset());
        let hls_priority = priority.saturating_add(if is_cold_cdn_url(hls_url) {
            COLD_HLS_PRIORITY_PENALTY
        } else {
            0
        });
        let is_audio_only = self.sdk_key == "ao";
        let extras = build_extras(self.sdk_key, line, resolution, dr_type, self.camera);

        let build = |url: &str,
                     stream_format: StreamFormat,
                     media_format: MediaFormat,
                     stream_priority: u32,
                     extras: serde_json::Value| {
            StreamInfo::builder(url, stream_format, media_format)
                .quality(quality_name)
                .bitrate(bitrate)
                .priority(stream_priority)
                .extras(extras)
                .codec(codec.as_ref())
                .fps(fps)
                .is_headers_needed(true)
                .is_audio_only(is_audio_only)
                .build()
        };

        match (!flv_url.is_empty(), !hls_url.is_empty()) {
            (true, true) => {
                streams.push(build(
                    flv_url,
                    StreamFormat::Flv,
                    MediaFormat::Flv,
                    priority,
                    extras.clone(),
                ));
                streams.push(build(
                    hls_url,
                    StreamFormat::Hls,
                    MediaFormat::Ts,
                    hls_priority,
                    extras,
                ));
            }
            (true, false) => {
                streams.push(build(
                    flv_url,
                    StreamFormat::Flv,
                    MediaFormat::Flv,
                    priority,
                    extras,
                ));
            }
            (false, true) => {
                streams.push(build(
                    hls_url,
                    StreamFormat::Hls,
                    MediaFormat::Ts,
                    hls_priority,
                    extras,
                ));
            }
            (false, false) => {}
        }

        (flv_url, hls_url)
    }
}

fn extract_sdk_streams(
    force_origin_quality: bool,
    stream_data: &DouyinStreamDataParsed,
    qualities: &[DouyinQuality<'_>],
    camera: Option<&str>,
    perspective_priority_offset: u32,
) -> Vec<StreamInfo> {
    let mut streams = Vec::with_capacity(stream_data.data.len() * 4);
    let quality_map: FxHashMap<&str, &DouyinQuality<'_>> =
        qualities.iter().map(|q| (q.sdk_key.as_ref(), q)).collect();
    let ao_data = force_origin_quality
        .then(|| stream_data.data.get("ao"))
        .flatten();

    let push_quality = |sdk_key: &str,
                        quality_data: &super::models::DouyinStreamDataQuality,
                        streams: &mut Vec<StreamInfo>| {
        let ctx = QualityContext {
            sdk_key,
            details: quality_map.get(sdk_key).copied(),
            base_priority: perspective_priority_offset
                .saturating_add(sdk_key_base_priority(sdk_key)),
            camera,
        };

        let is_origin = sdk_key == "origin";
        let main_flv_override = forced_origin_flv(
            is_origin,
            &quality_data.main.flv,
            ao_data.map(|ao| ao.main.flv.as_str()),
        );

        let main_urls = ctx.push_line(
            StreamLine::Main,
            &quality_data.main,
            None,
            main_flv_override.as_deref(),
            ("", ""),
            streams,
        );

        if let Some(backup) = &quality_data.backup {
            let backup_flv_override = forced_origin_flv(
                is_origin,
                &backup.flv,
                ao_data
                    .and_then(|ao| ao.backup.as_ref())
                    .map(|b| b.flv.as_str()),
            );

            ctx.push_line(
                StreamLine::Backup,
                backup,
                Some(&quality_data.main.sdk_params),
                backup_flv_override.as_deref(),
                main_urls,
                streams,
            );
        }
    };

    let is_disabled = |sdk_key: &str| quality_map.get(sdk_key).is_some_and(|q| q.disable > 0);

    for (sdk_key, quality_data) in &stream_data.data {
        if sdk_key != "auto" && !is_disabled(sdk_key) {
            push_quality(sdk_key, quality_data, &mut streams);
        }
    }

    // If every video quality was marked disabled (even when `ao` audio-only is present),
    // retain disabled video qualities rather than degrading to audio-only or empty.
    if !streams.iter().any(|s| !s.is_audio_only) {
        for (sdk_key, quality_data) in &stream_data.data {
            if sdk_key != "auto" && is_disabled(sdk_key) {
                push_quality(sdk_key, quality_data, &mut streams);
            }
        }
    }

    if streams.is_empty()
        && let Some(auto_data) = stream_data.data.get("auto")
    {
        push_quality("auto", auto_data, &mut streams);
    }

    streams
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn push_legacy_group(
    url_map: &FxHashMap<Cow<'_, str>, Cow<'_, str>>,
    fallback_url: &str,
    default_resolution: &str,
    stream_format: StreamFormat,
    media_format: MediaFormat,
    streams: &mut Vec<StreamInfo>,
) {
    let push = |streams: &mut Vec<StreamInfo>, quality: &str, url: &str| {
        let priority = legacy_quality_priority(quality)
            + if stream_format == StreamFormat::Hls && is_cold_cdn_url(url) {
                COLD_HLS_PRIORITY_PENALTY
            } else {
                0
            };
        streams.push(
            StreamInfo::builder(url, stream_format, media_format)
                .quality(quality)
                .priority(priority)
                .is_headers_needed(true)
                .build(),
        );
    };

    let before = streams.len();
    for (quality, url) in url_map {
        if !url.is_empty() {
            push(streams, quality.as_ref(), url.as_ref());
        }
    }

    if streams.len() == before && !fallback_url.is_empty() {
        let quality = if default_resolution.is_empty() {
            "default"
        } else {
            default_resolution
        };
        push(streams, quality, fallback_url);
    }
}

fn extract_legacy_streams(stream_url: &DouyinStreamUrl) -> Vec<StreamInfo> {
    let mut streams =
        Vec::with_capacity(stream_url.flv_pull_url.len() + stream_url.hls_pull_url_map.len() + 2);

    let rtmp_fallback = if is_http_url(&stream_url.rtmp_pull_url) {
        stream_url.rtmp_pull_url.as_ref()
    } else {
        ""
    };
    push_legacy_group(
        &stream_url.flv_pull_url,
        rtmp_fallback,
        &stream_url.default_resolution,
        StreamFormat::Flv,
        MediaFormat::Flv,
        &mut streams,
    );
    push_legacy_group(
        &stream_url.hls_pull_url_map,
        &stream_url.hls_pull_url,
        &stream_url.default_resolution,
        StreamFormat::Hls,
        MediaFormat::Ts,
        &mut streams,
    );

    sort_streams(&mut streams);
    streams
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::extractor::default::default_client;

    fn parse_streams(stream_url_json: Value, force_origin_quality: bool) -> Vec<StreamInfo> {
        let raw = stream_url_json.to_string();
        let stream_url: DouyinStreamUrl<'_> = serde_json::from_str(&raw).unwrap();
        let config = Douyin::new(
            "https://live.douyin.com/123456".to_string(),
            default_client(),
            None,
            None,
        )
        .force_origin_quality(force_origin_quality);
        extract_streams(&config, &stream_url).unwrap()
    }

    fn sdk_stream_url(qualities: Value, stream_data: Value) -> Value {
        json!({
            "live_core_sdk_data": {
                "pull_data": {
                    "options": {
                        "qualities": qualities
                    },
                    "stream_data": stream_data.to_string()
                }
            }
        })
    }

    #[test]
    fn sdk_params_fills_hidden_origin_normalizes_codecs_and_preserves_bps_bitrate() {
        let qualities = json!([
            {
                "name": "蓝光",
                "sdk_key": "uhd",
                "v_codec": "264",
                "resolution": "1920x1080",
                "level": 4,
                "v_bit_rate": 8_000_000,
                "fps": 30
            },
            {
                "name": "超清",
                "sdk_key": "hd",
                "v_codec": "265",
                "resolution": "640x360",
                "level": 3,
                "v_bit_rate": 1_500_000,
                "fps": 25
            },
            {
                "name": "标清",
                "sdk_key": "ld",
                "v_codec": "265",
                "resolution": "480x854",
                "level": 1,
                "v_bit_rate": 1_000_000,
                "fps": 25
            }
        ]);

        let stream_data = json!({
            "data": {
                "origin": {
                    "main": {
                        "flv": "https://cdn.example.com/stream.flv",
                        "hls": "",
                        "sdk_params": json!({
                            "VCodec": "bytevc1",
                            "vbitrate": 15_820_800,
                            "resolution": "1920x1080",
                            "gop": 4,
                            "drType": "hdr10",
                            "fps": 60
                        }).to_string()
                    }
                },
                "uhd": {
                    "main": {
                        "flv": "https://cdn.example.com/stream_uhd.flv",
                        "hls": "",
                        "sdk_params": ""
                    }
                },
                "hd": {
                    "main": {
                        "flv": "https://cdn.example.com/stream_hd.flv",
                        "hls": "",
                        "sdk_params": json!({
                            "VCodec": "H264",
                            "vbitrate": "4000000",
                            "resolution": "1280x720",
                            "drType": "sdr",
                            "fps": 59.94
                        }).to_string()
                    }
                },
                "ld": {
                    "main": {
                        "flv": "https://cdn.example.com/stream_ld.flv",
                        "hls": "",
                        "sdk_params": "{malformed"
                    }
                }
            }
        });

        let streams = parse_streams(sdk_stream_url(qualities, stream_data), false);
        assert_eq!(streams.len(), 4);

        let origin = &streams[0];
        assert_eq!(origin.quality, "原画");
        assert_eq!(origin.codec, "hevc");
        assert_eq!(origin.bitrate, 15_820_800);
        assert_eq!(origin.fps, 60.0);
        assert_eq!(origin.priority, 0);
        assert_eq!(
            origin.extras,
            Some(json!({
                "sdk_key": "origin",
                "resolution": "1920x1080",
                "line": "main",
                "dr_type": "hdr10"
            }))
        );

        let uhd = &streams[1];
        assert_eq!(uhd.quality, "蓝光");
        assert_eq!(uhd.codec, "avc");
        assert_eq!(uhd.bitrate, 8_000_000);
        assert_eq!(uhd.fps, 30.0);
        assert_eq!(uhd.priority, 20);
        assert_eq!(
            uhd.extras,
            Some(json!({
                "sdk_key": "uhd",
                "resolution": "1920x1080",
                "line": "main"
            }))
        );

        let hd = &streams[2];
        assert_eq!(hd.quality, "超清");
        assert_eq!(hd.codec, "avc");
        assert_eq!(hd.bitrate, 4_000_000);
        assert_eq!(hd.fps, 59.94);
        assert_eq!(hd.priority, 50);
        assert_eq!(
            hd.extras,
            Some(json!({
                "sdk_key": "hd",
                "resolution": "1280x720",
                "line": "main"
            }))
        );

        let ld = &streams[3];
        assert_eq!(ld.quality, "标清");
        assert_eq!(ld.codec, "hevc");
        assert_eq!(ld.bitrate, 1_000_000);
        assert_eq!(ld.fps, 25.0);
        assert_eq!(ld.priority, 70);
    }

    #[test]
    fn priority_ordering_and_backup_line_inheritance_and_dedup() {
        let stream_data = json!({
            "data": {
                "ao": {
                    "main": { "flv": "https://main.example.com/ao.flv?only_audio=1" }
                },
                "custom_tier": {
                    "main": { "flv": "https://main.example.com/custom.flv" }
                },
                "uhd": { "main": { "flv": "https://main.example.com/uhd.flv" } },
                "xuhd": {
                    "main": { "flv": "", "hls": "" },
                    "backup": { "flv": "https://backup.example.com/xuhd.flv" }
                },
                "origin": {
                    "main": {
                        "flv": "https://main.example.com/origin.flv",
                        "hls": "https://shared.example.com/origin.m3u8",
                        "sdk_params": json!({
                            "VCodec": "h264",
                            "vbitrate": 12_000_000,
                            "resolution": "1920x1080",
                            "fps": 60
                        }).to_string()
                    },
                    "backup": {
                        "flv": "https://backup.example.com/origin.flv",
                        "hls": "https://shared.example.com/origin.m3u8",
                        "sdk_params": ""
                    }
                }
            }
        });

        let streams = parse_streams(sdk_stream_url(json!([]), stream_data), false);
        let summary: Vec<(&str, StreamFormat, u32, &str)> = streams
            .iter()
            .map(|s| {
                let extras = s.extras.as_ref().unwrap();
                (
                    extras["sdk_key"].as_str().unwrap(),
                    s.stream_format,
                    s.priority,
                    extras["line"].as_str().unwrap(),
                )
            })
            .collect();

        assert_eq!(
            summary,
            vec![
                ("origin", StreamFormat::Flv, 0, "main"),
                ("origin", StreamFormat::Hls, 0, "main"),
                ("origin", StreamFormat::Flv, 1, "backup"),
                ("xuhd", StreamFormat::Flv, 11, "backup"),
                ("uhd", StreamFormat::Flv, 20, "main"),
                ("custom_tier", StreamFormat::Flv, 90, "main"),
                ("ao", StreamFormat::Flv, 100, "main"),
            ]
        );

        // Backup inherits main's sdk_params metadata and leaves extras.cdn unset.
        let origin_backup = &streams[2];
        assert_eq!(origin_backup.url, "https://backup.example.com/origin.flv");
        assert_eq!(origin_backup.codec, "avc");
        assert_eq!(origin_backup.bitrate, 12_000_000);
        assert_eq!(origin_backup.fps, 60.0);
        assert_eq!(
            origin_backup.extras.as_ref().unwrap().get("resolution"),
            Some(&json!("1920x1080"))
        );
        assert!(origin_backup.extras.as_ref().unwrap().get("cdn").is_none());

        assert!(streams.last().unwrap().is_audio_only);
        assert!(!streams[0].is_audio_only);
    }

    #[test]
    fn force_origin_quality_rewrites_or4_without_options_entry_and_handles_backup() {
        let stream_data = json!({
            "data": {
                "origin": {
                    "main": {
                        "flv": "https://main.example.com/stream_or4.flv?expire=1",
                        "sdk_params": json!({
                            "VCodec": "bytevc1",
                            "vbitrate": 18_000_000,
                            "resolution": "1080x1920",
                            "fps": 60
                        }).to_string()
                    },
                    "backup": {
                        "flv": "https://backup.example.com/stream_or4.flv?expire=2"
                    }
                },
                "ao": {
                    "main": {
                        "flv": "https://main.example.com/stream.flv?expire=1&only_audio=1"
                    },
                    "backup": {
                        "flv": "https://backup.example.com/stream.flv?only_audio=1&expire=2"
                    }
                }
            }
        });

        let streams = parse_streams(sdk_stream_url(json!([]), stream_data), true);
        assert_eq!(
            streams[0].url,
            "https://main.example.com/stream.flv?expire=1"
        );
        assert_eq!(streams[0].priority, 0);
        assert_eq!(streams[0].codec, "hevc");
        assert_eq!(streams[0].bitrate, 18_000_000);
        assert_eq!(
            streams[1].url,
            "https://backup.example.com/stream.flv?expire=2"
        );
        assert_eq!(streams[1].priority, 1);
        assert_eq!(streams[1].codec, "hevc");

        // Raw origin URLs without `_or4.` are kept intact.
        let raw_origin = json!({
            "data": {
                "origin": { "main": { "flv": "https://main.example.com/stream-raw.flv" } },
                "ao": { "main": { "flv": "https://main.example.com/stream-ao.flv?only_audio=1" } }
            }
        });
        let raw_streams = parse_streams(sdk_stream_url(json!([]), raw_origin), true);
        assert_eq!(
            raw_streams[0].url,
            "https://main.example.com/stream-raw.flv"
        );
    }

    #[test]
    fn legacy_fallback_sorts_by_quality_and_uses_single_url_fallbacks() {
        let map_streams = parse_streams(
            json!({
                "flv_pull_url": {
                    "SD1": "https://example.com/sd1.flv",
                    "FULL_HD1": "https://example.com/fhd.flv",
                    "ORIGION": "https://example.com/origin.flv",
                    "HD1": "https://example.com/hd1.flv"
                },
                "hls_pull_url_map": {
                    "ORIGION": "https://example.com/origin.m3u8"
                }
            }),
            false,
        );
        let order: Vec<(&str, StreamFormat, u32)> = map_streams
            .iter()
            .map(|s| (s.quality.as_str(), s.stream_format, s.priority))
            .collect();
        assert_eq!(
            order,
            vec![
                ("ORIGION", StreamFormat::Flv, 0),
                ("ORIGION", StreamFormat::Hls, 0),
                ("FULL_HD1", StreamFormat::Flv, 20),
                ("HD1", StreamFormat::Flv, 50),
                ("SD1", StreamFormat::Flv, 70),
            ]
        );

        let single_streams = parse_streams(
            json!({
                "default_resolution": "FULL_HD1",
                "rtmp_pull_url": "http://example.com/single.flv",
                "hls_pull_url": "http://example.com/single.m3u8"
            }),
            false,
        );
        assert_eq!(single_streams.len(), 2);
        assert_eq!(single_streams[0].url, "http://example.com/single.flv");
        assert_eq!(single_streams[0].priority, 20);
        assert_eq!(single_streams[1].url, "http://example.com/single.m3u8");
        assert_eq!(single_streams[1].priority, 20);

        // Non-HTTP rtmp:// URLs are not mislabelled as HTTP-FLV.
        let non_http = parse_streams(
            json!({
                "rtmp_pull_url": "rtmp://example.com/live/stream",
                "hls_pull_url": "https://example.com/fallback.m3u8"
            }),
            false,
        );
        assert_eq!(non_http.len(), 1);
        assert_eq!(non_http[0].stream_format, StreamFormat::Hls);
    }

    #[test]
    fn disabled_qualities_are_skipped_with_all_disabled_fallback_and_cold_hls_demoted() {
        let qualities = json!([
            {"name": "蓝光帧彩", "sdk_key": "xuhd", "disable": 1, "level": 7},
            {"name": "蓝光", "sdk_key": "uhd", "disable": 0, "level": 4}
        ]);
        let stream_data = json!({
            "data": {
                "auto": {
                    "main": {"flv": "https://pull-flv-f1.example.com/auto.flv"}
                },
                "xuhd": {
                    "main": {"flv": "https://pull-flv-f1.example.com/xuhd.flv"}
                },
                "uhd": {
                    "main": {
                        "flv": "https://pull-cold-f1.example.com/uhd.flv",
                        "hls": "https://pull-cold-f1.example.com/uhd.m3u8"
                    },
                    "backup": {
                        "flv": "https://pull-flv-f11.example.com/uhd_bak.flv",
                        "hls": "https://pull-cold-f11.example.com/uhd_bak.m3u8"
                    }
                }
            }
        });
        let streams = parse_streams(sdk_stream_url(qualities, stream_data), false);
        let summary: Vec<(&str, StreamFormat, u32)> = streams
            .iter()
            .map(|s| (s.url.as_str(), s.stream_format, s.priority))
            .collect();
        // Disabled `xuhd` and `auto` are omitted; `pull-cold-*` HLS is demoted behind both main
        // and backup FLV, while `pull-cold-*` FLV stays unpenalized at priority 20.
        assert_eq!(
            summary,
            vec![
                (
                    "https://pull-cold-f1.example.com/uhd.flv",
                    StreamFormat::Flv,
                    20
                ),
                (
                    "https://pull-flv-f11.example.com/uhd_bak.flv",
                    StreamFormat::Flv,
                    21
                ),
                (
                    "https://pull-cold-f1.example.com/uhd.m3u8",
                    StreamFormat::Hls,
                    25
                ),
                (
                    "https://pull-cold-f11.example.com/uhd_bak.m3u8",
                    StreamFormat::Hls,
                    26
                ),
            ]
        );

        // When every video quality is marked disabled, disabled video is retained even when
        // audio-only `ao` is present (never silently degrading to audio-only).
        let all_disabled = parse_streams(
            sdk_stream_url(
                json!([{"name": "原画", "sdk_key": "origin", "disable": 1}]),
                json!({
                    "data": {
                        "origin": {"main": {"flv": "https://example.com/only.flv"}},
                        "ao": {"main": {"flv": "https://example.com/ao.flv?only_audio=1"}}
                    }
                }),
            ),
            false,
        );
        assert_eq!(all_disabled.len(), 2);
        assert_eq!(all_disabled[0].url, "https://example.com/only.flv");
        assert!(!all_disabled[0].is_audio_only);
        assert!(all_disabled[1].is_audio_only);

        // Legacy cold HLS (case-insensitive scheme and host) also receives the penalty while FLV does not.
        let legacy_cold = parse_streams(
            json!({
                "flv_pull_url": {"ORIGION": "https://pull-cold-f1.example.com/orig.flv"},
                "hls_pull_url_map": {"ORIGION": "HTTPS://PULL-COLD-f1.example.com/orig.m3u8"}
            }),
            false,
        );
        assert_eq!(legacy_cold[0].stream_format, StreamFormat::Flv);
        assert_eq!(legacy_cold[0].priority, 0);
        assert_eq!(legacy_cold[1].stream_format, StreamFormat::Hls);
        assert_eq!(legacy_cold[1].priority, 5);
    }

    #[test]
    fn double_screen_preserves_sorted_cameras_and_primary_failover_with_dedup() {
        let make_pull = |flv: &str| {
            json!({
                "options": {"qualities": []},
                "stream_data": json!({"data": {"origin": {"main": {"flv": flv}}}}).to_string()
            })
        };
        let cam_a_with_alias = json!({
            "options": {"qualities": []},
            "stream_data": json!({
                "data": {
                    "origin": {"main": {"flv": "https://example.com/cam_a.flv"}},
                    "uhd": {"main": {"flv": "https://example.com/cam_a.flv"}}
                }
            }).to_string()
        });
        let payload = json!({
            "live_core_sdk_data": {"pull_data": make_pull("https://example.com/primary.flv")},
            "pull_datas": {
                "cam_b": make_pull("https://example.com/cam_b.flv"),
                "cam_a": cam_a_with_alias,
                "cam_dup": make_pull("https://example.com/cam_a.flv"),
                "cam_empty": make_pull("")
            }
        });

        let raw = payload.to_string();
        let parsed: DouyinStreamUrl<'_> = serde_json::from_str(&raw).unwrap();

        let double_cfg = Douyin::new(
            "https://live.douyin.com/12345".to_string(),
            default_client(),
            None,
            None,
        )
        .double_screen(true);
        let streams = extract_streams(&double_cfg, &parsed).unwrap();
        let summary: Vec<(&str, u32, Option<&str>)> = streams
            .iter()
            .map(|s| {
                (
                    s.url.as_str(),
                    s.priority,
                    s.extras
                        .as_ref()
                        .and_then(|e| e.get("camera"))
                        .and_then(serde_json::Value::as_str),
                )
            })
            .collect();
        // Intra-perspective alias (`uhd` in `cam_a`) stays intact deterministically, while
        // cross-perspective duplicate (`cam_dup`) is suppressed and primary is kept as failover.
        assert_eq!(
            summary,
            vec![
                ("https://example.com/cam_a.flv", 0, Some("cam_a")),
                ("https://example.com/cam_a.flv", 20, Some("cam_a")),
                ("https://example.com/cam_b.flv", 1_000, Some("cam_b")),
                ("https://example.com/primary.flv", 2_000, None),
            ]
        );

        // With `double_screen = false`, only the primary perspective is emitted.
        let single_cfg = double_cfg.double_screen(false);
        let single_streams = extract_streams(&single_cfg, &parsed).unwrap();
        assert_eq!(single_streams.len(), 1);
        assert_eq!(single_streams[0].url, "https://example.com/primary.flv");
        assert_eq!(single_streams[0].priority, 0);
    }
}
