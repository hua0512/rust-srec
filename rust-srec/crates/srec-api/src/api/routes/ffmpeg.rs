//! FFmpeg tool capability probe endpoints.
//!
//! `capabilities` exposes the host FFmpeg binary's compiled software encoders
//! and verified working hardware encoders so the web UI can badge available
//! accelerators and codecs in the **Convert** and **Burn chat in**
//! configuration forms. `playback` tells the player whether HEVC video can be
//! converted for it, and what is missing otherwise.

use axum::{Json, Router, extract::State, routing::get};
use srec_processors::hevc_playback::UnavailableReason;

use crate::api::error::ApiResult;
use crate::api::extract::ApiQuery;
use crate::api::server::AppState;

/// Create the FFmpeg tools router (mounted at `/api/tools/ffmpeg`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/capabilities", get(ffmpeg_capabilities))
        .route("/playback", get(ffmpeg_playback))
}

/// Query parameters for `GET /api/tools/ffmpeg/capabilities`.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams)]
#[serde(default)]
pub struct FfmpegCapabilitiesQuery {
    /// Bypass the cached probe result and re-probe the host FFmpeg binary and
    /// GPU encoders.
    pub refresh: bool,
}

/// Host FFmpeg binary and hardware video encoding capabilities.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct FfmpegCapabilitiesResponse {
    /// Resolved FFmpeg executable path (`FFMPEG_PATH` or `"ffmpeg"`).
    pub ffmpeg_path: String,
    /// Whether the FFmpeg binary spawned and reported a version.
    pub available: bool,
    /// Version identifier reported by `ffmpeg -version`, if available.
    pub version: Option<String>,
    /// Compiled software video encoders supported by the UI (canonical FFmpeg
    /// names such as `libx264`, `libx265`, `libsvtav1`).
    pub software_encoders: Vec<String>,
    /// Hardware acceleration methods (`cuda`, `qsv`, `vaapi`, `videotoolbox`,
    /// `d3d11va`, `vulkan`) with at least one verified working encoder on this
    /// host.
    pub hardware_accelerators: Vec<String>,
    /// Verified working hardware video encoders on this host (canonical FFmpeg
    /// names such as `h264_nvenc`, `hevc_qsv`, `h264_vaapi`, `av1_amf`).
    pub hardware_encoders: Vec<String>,
    /// Accessible Linux DRI render nodes discovered on this host (e.g.
    /// `["/dev/dri/renderD128"]`). Empty on non-Linux hosts.
    pub dri_devices: Vec<String>,
}

impl From<srec_processors::FfmpegCapabilities> for FfmpegCapabilitiesResponse {
    fn from(caps: srec_processors::FfmpegCapabilities) -> Self {
        Self {
            ffmpeg_path: caps.ffmpeg_path,
            available: caps.available,
            version: caps.version,
            software_encoders: caps.software_encoders,
            hardware_accelerators: caps.hardware_accelerators,
            hardware_encoders: caps.hardware_encoders,
            dri_devices: caps.dri_devices,
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/tools/ffmpeg/capabilities",
    tag = "tools",
    params(FfmpegCapabilitiesQuery),
    responses(
        (status = 200, description = "Host FFmpeg binary and verified hardware encoding capabilities", body = FfmpegCapabilitiesResponse),
        (status = 401, description = "Unauthorized", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn ffmpeg_capabilities(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<FfmpegCapabilitiesQuery>,
) -> ApiResult<Json<FfmpegCapabilitiesResponse>> {
    // Hold the async mutex across the probe so concurrent requests share a
    // single FFmpeg capability probe instead of spawning duplicate subprocesses.
    let mut cache = state.ffmpeg_capabilities_cache.lock().await;
    if !query.refresh
        && let Some(cached) = cache.as_ref()
    {
        return Ok(Json(FfmpegCapabilitiesResponse::from(cached.clone())));
    }

    let probed = srec_processors::probe_host_ffmpeg_capabilities().await;
    *cache = Some(probed.clone());
    Ok(Json(FfmpegCapabilitiesResponse::from(probed)))
}

/// Whether HEVC video can be converted to H.264 for playback.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct FfmpegPlaybackResponse {
    /// Version of the FFmpeg used for playback (`PLAYBACK_FFMPEG_PATH`, then
    /// `FFMPEG_PATH`, then `"ffmpeg"`), if it runs.
    pub version: Option<String>,
    /// H.264 encoder the conversions use.
    pub encoder: Option<String>,
    /// Why no video can be converted; `null` when it can.
    pub unavailable: Option<ConversionUnavailable>,
    /// Why FLV, live or recorded, cannot be converted; `null` when it can.
    pub flv_unavailable: Option<ConversionUnavailable>,
}

/// What the FFmpeg for playback lacks.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct ConversionUnavailable {
    /// `ffmpeg_missing`, `ffmpeg_too_old`, `hevc_decoder_missing` or
    /// `h264_encoder_missing`.
    pub reason: &'static str,
    /// Oldest FFmpeg release that would do, for `ffmpeg_too_old`.
    pub required_version: Option<String>,
}

impl From<UnavailableReason> for ConversionUnavailable {
    fn from(reason: UnavailableReason) -> Self {
        let (reason, required) = match reason {
            UnavailableReason::FfmpegMissing => ("ffmpeg_missing", None),
            UnavailableReason::FfmpegTooOld { required } => ("ffmpeg_too_old", Some(required)),
            UnavailableReason::HevcDecoderMissing => ("hevc_decoder_missing", None),
            UnavailableReason::H264EncoderMissing => ("h264_encoder_missing", None),
        };
        Self {
            reason,
            required_version: required.map(|(major, minor)| format!("{major}.{minor}")),
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/tools/ffmpeg/playback",
    tag = "tools",
    responses(
        (status = 200, description = "Whether HEVC video can be converted for playback", body = FfmpegPlaybackResponse),
        (status = 401, description = "Unauthorized", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn ffmpeg_playback(State(state): State<AppState>) -> Json<FfmpegPlaybackResponse> {
    let status = state.hevc_converter.status().await;
    Json(FfmpegPlaybackResponse {
        version: status.ffmpeg_version,
        encoder: status.encoder.map(str::to_owned),
        unavailable: status.unavailable.map(ConversionUnavailable::from),
        flv_unavailable: status.flv_unavailable.map(ConversionUnavailable::from),
    })
}
