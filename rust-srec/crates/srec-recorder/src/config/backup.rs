//! Versioned configuration backup contract shared by transport and application layers.

use jiff::{Timestamp, civil::DateTime};
use serde::de::Error as _;
use serde::{Deserialize, Serialize};

use srec_sqlite::models::GlobalConfigDbModel;
use srec_sqlite::repositories::credential_selections::SELECTION_KEY;
use srec_sqlite::repositories::engines::ENGINE_KEY;

mod filter_timezones;
pub use filter_timezones::{EXPORT_SCHEMA_VERSION, export_filter_config, import_filter_config};

/// Schema of bundles that carry managed credential profiles or selections.
pub const MANAGED_CREDENTIAL_SCHEMA_VERSION: &str = "1.0.0";

pub fn schema_version_at_least(version: &str, min: (u32, u32, u32)) -> bool {
    fn parse_segment(segment: &str) -> Option<u32> {
        let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        digits.parse().ok()
    }

    let mut parts = version.split('.');
    let Some(major) = parts.next().and_then(parse_segment) else {
        return false;
    };
    let Some(minor) = parts.next().and_then(parse_segment) else {
        return false;
    };
    let Some(patch) = parts.next().and_then(parse_segment) else {
        return false;
    };

    (major, minor, patch) >= min
}

fn parse_timestamp_ms_str(value: &str) -> Result<i64, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("timestamp string is empty".to_string());
    }

    if let Ok(timestamp) = value.parse::<Timestamp>() {
        return Ok(srec_sqlite::time::datetime_to_ms(timestamp));
    }
    if let Ok(timestamp) = Timestamp::strptime("%Y-%m-%d %H:%M:%S%.f%:z", value) {
        return Ok(srec_sqlite::time::datetime_to_ms(timestamp));
    }
    if let Ok(timestamp) = DateTime::strptime("%Y-%m-%d %H:%M:%S%.f", value)
        .and_then(|wall| jiff::tz::TimeZone::UTC.to_timestamp(wall))
    {
        return Ok(srec_sqlite::time::datetime_to_ms(timestamp));
    }

    if let Ok(ms) = value.parse::<i64>() {
        return Ok(ms);
    }

    Err(format!(
        "invalid timestamp value '{value}' (expected RFC3339 or epoch ms)"
    ))
}

/// Timestamp wire shape accepted by `deserialize_timestamp_ms` and
/// `deserialize_opt_timestamp_ms`: epoch milliseconds, or a string parsed by
/// `parse_timestamp_ms_str`.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawTimestamp {
    Ms(i64),
    Str(String),
}

impl RawTimestamp {
    fn into_ms(self) -> Result<i64, String> {
        match self {
            Self::Ms(ms) => Ok(ms),
            Self::Str(s) => parse_timestamp_ms_str(&s),
        }
    }
}

fn deserialize_timestamp_ms<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    RawTimestamp::deserialize(deserializer)?
        .into_ms()
        .map_err(D::Error::custom)
}

fn deserialize_opt_timestamp_ms<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<RawTimestamp>::deserialize(deserializer)? {
        None => Ok(None),
        Some(raw) => raw.into_ms().map(Some).map_err(D::Error::custom),
    }
}

fn default_streamer_state() -> String {
    "NOT_LIVE".to_string()
}

fn default_notification_event_log_retention_days() -> i32 {
    30
}

/// Unwraps double-encoded JSON values.
pub fn unwrap_json_value(mut v: serde_json::Value) -> serde_json::Value {
    while let Some(s) = v.as_str() {
        if let Ok(inner) = serde_json::from_str::<serde_json::Value>(s) {
            v = inner;
        } else {
            break;
        }
    }
    v
}

/// Converts a JSON value to a database string representation.
/// Normalizes null and empty strings to an empty string so that
/// `parse_or_default` in resolver.rs handles them correctly.
pub fn json_value_to_db_string(v: serde_json::Value) -> String {
    let v = unwrap_json_value(v);
    match &v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) if s.is_empty() => String::new(),
        _ => v.to_string(),
    }
}

// ============================================================================
// Export Data Models
// ============================================================================

/// Complete configuration export bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigExport {
    /// Schema version for compatibility checking.
    pub version: String,
    /// ISO 8601 timestamp of export.
    pub exported_at: String,
    /// Global configuration.
    pub global_config: GlobalConfigExport,
    /// All templates.
    pub templates: Vec<TemplateExport>,
    /// All streamers with their filters.
    pub streamers: Vec<StreamerExport>,
    /// All engine configurations.
    pub engines: Vec<EngineExport>,
    /// All platform configurations.
    pub platforms: Vec<PlatformExport>,
    /// All notification channels with subscriptions.
    pub notification_channels: Vec<NotificationChannelExport>,
    /// All job presets (processor configurations).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub job_presets: Vec<JobPresetExport>,
    /// All pipeline presets (workflow configurations).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipeline_presets: Vec<PipelinePresetExport>,
    /// All pipeline recipes (multi-stage outcome bundles).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipeline_recipes: Vec<PipelineRecipeExport>,
    /// All users (authentication accounts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<UserExport>,
    /// Secret-bearing profiles, present only in the managed-credential format.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential_profiles: Vec<CredentialProfileExport>,
    /// Saved proxies, logins included; routes name them. Present only in the
    /// managed-credential format.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxies: Vec<ProxyExport>,
}

/// A saved proxy in a backup. Bundles name proxies; IDs stay local to each
/// installation.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyExport {
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl std::fmt::Debug for ProxyExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyExport")
            .field("name", &self.name)
            .field("login", &"[redacted]")
            .finish()
    }
}

impl ProxyExport {
    pub fn endpoint(&self) -> crate::proxies::ProxyEndpoint {
        crate::proxies::ProxyEndpoint {
            url: self.url.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
        }
    }
}

/// A route in a backup, naming its proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BackupRoute {
    Inherit,
    Direct,
    System,
    Proxy { name: String },
}

impl BackupRoute {
    /// The route a stored route writes, naming proxies through `names`
    /// (entry ID to name).
    pub fn from_route(
        route: &crate::proxies::ProxyRoute,
        names: &std::collections::HashMap<String, String>,
    ) -> crate::Result<Self> {
        use crate::proxies::ProxyRoute;
        Ok(match route {
            ProxyRoute::Inherit => Self::Inherit,
            ProxyRoute::Direct => Self::Direct,
            ProxyRoute::System => Self::System,
            ProxyRoute::Proxy { id } => Self::Proxy {
                name: names
                    .get(id)
                    .cloned()
                    .ok_or_else(|| crate::proxies::ProxyError::Missing(id.clone()))?,
            },
        })
    }

    /// The stored route, finding proxies through `ids`: entry IDs by
    /// [`crate::proxies::name_key`]. The error is a name `ids` lacks.
    pub fn to_route(
        &self,
        ids: &std::collections::HashMap<String, String>,
    ) -> std::result::Result<crate::proxies::ProxyRoute, &str> {
        use crate::proxies::ProxyRoute;
        Ok(match self {
            Self::Inherit => ProxyRoute::Inherit,
            Self::Direct => ProxyRoute::Direct,
            Self::System => ProxyRoute::System,
            Self::Proxy { name } => ProxyRoute::Proxy {
                id: ids
                    .get(&crate::proxies::name_key(name))
                    .ok_or(name.as_str())?
                    .clone(),
            },
        })
    }

    /// The `proxy_config` a backup without saved proxies carries instead:
    /// releases before saved proxies read only that.
    pub fn legacy_config(&self) -> Option<serde_json::Value> {
        match self {
            Self::Inherit | Self::Proxy { .. } => None,
            Self::Direct => Some(serde_json::json!({"enabled": false})),
            Self::System => Some(serde_json::json!({"enabled": true, "use_system_proxy": true})),
        }
    }
}

/// Explicit sensitive backup representation. Ordinary profile DTOs never serialize material.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialProfileExport {
    pub id: String,
    /// Profiles belong to this platform; any scope on it may select them.
    pub platform: String,
    pub label: String,
    pub enabled: bool,
    pub cookies: String,
    pub refresh_token: Option<String>,
    pub access_token: Option<String>,
    pub reauth_config: Option<serde_json::Value>,
    /// The account's own route; absent keeps the stored route on a merge
    /// and inherits on a replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_route: Option<BackupRoute>,
    /// The sites a Streamlink account is for; absent keeps the stored sites
    /// on a merge and names none on a replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sites: Option<Vec<String>>,
}

impl std::fmt::Debug for CredentialProfileExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialProfileExport")
            .field("id", &self.id)
            .field("material", &"[redacted]")
            .finish()
    }
}

impl ConfigExport {
    /// Filtering callers must keep profile dependencies or reject the incomplete
    /// graph. This also prevents a concurrent owner deletion producing a lossy backup.
    pub fn validate_credential_graph(&self) -> crate::Result<()> {
        use std::collections::{HashMap, HashSet};
        let platforms: HashSet<&str> = self
            .platforms
            .iter()
            .map(|p| p.platform_name.as_str())
            .collect();
        let profiles: HashMap<_, _> = self
            .credential_profiles
            .iter()
            .map(|p| (p.id.as_str(), p))
            .collect();
        if profiles.len() != self.credential_profiles.len() {
            return Err(crate::Error::validation(
                "duplicate credential profile in export",
            ));
        }
        if profiles
            .values()
            .any(|profile| !platforms.contains(profile.platform.as_str()))
        {
            return Err(crate::Error::validation(
                "export omits a credential profile platform",
            ));
        }
        let check = |selection: &crate::credentials::CredentialSelection,
                     platform: &str|
         -> crate::Result<()> {
            selection.validate()?;
            for id in selection.profile_ids() {
                let profile = profiles.get(id).ok_or_else(|| {
                    crate::Error::validation("export omits a referenced credential profile")
                })?;
                if profile.platform != platform {
                    return Err(crate::Error::validation(
                        "export contains a credential profile reference from another platform",
                    ));
                }
            }
            Ok(())
        };
        for platform in &self.platforms {
            if let Some(selection) = &platform.credential_selection {
                check(selection, &platform.platform_name)?;
            }
        }
        for template in &self.templates {
            if let Some(entries) = template
                .platform_overrides
                .as_ref()
                .and_then(serde_json::Value::as_object)
            {
                for (platform, value) in entries {
                    if let Some(selection) = value.get(SELECTION_KEY) {
                        if !platforms.contains(platform.as_str()) {
                            return Err(crate::Error::validation(
                                "export omits a template policy platform",
                            ));
                        }
                        check(
                            &crate::credentials::CredentialSelection::from_value(
                                selection.clone(),
                            )?,
                            platform,
                        )?;
                    }
                }
            }
        }
        for streamer in &self.streamers {
            if let Some(selection) = streamer
                .streamer_specific_config
                .as_ref()
                .and_then(|v| v.get(SELECTION_KEY))
            {
                if !platforms.contains(streamer.platform.as_str()) {
                    return Err(crate::Error::validation(
                        "export omits a streamer policy dependency",
                    ));
                }
                check(
                    &crate::credentials::CredentialSelection::from_value(selection.clone())?,
                    &streamer.platform,
                )?;
            }
        }
        Ok(())
    }

    /// Compute from the selected graph, including explicit inherit/none policies.
    pub fn has_managed_credentials(&self) -> bool {
        !self.credential_profiles.is_empty()
            || self
                .platforms
                .iter()
                .any(|p| p.credential_selection.is_some())
            || self.templates.iter().any(|t| {
                t.platform_overrides
                    .as_ref()
                    .and_then(serde_json::Value::as_object)
                    .is_some_and(|entries| entries.values().any(has_selection))
            })
            || self.streamers.iter().any(|s| {
                s.streamer_specific_config
                    .as_ref()
                    .is_some_and(has_selection)
            })
    }

    /// Saved proxies need the managed format: older releases cannot read
    /// routes that name them.
    pub fn needs_managed_format(&self) -> bool {
        self.has_managed_credentials() || !self.proxies.is_empty()
    }

    /// Picks the schema version and the proxy form it carries. Bundles
    /// without managed credentials or saved proxies stay readable by
    /// releases before saved proxies, which read `proxy_config` only.
    pub fn update_schema_version(&mut self) {
        if !self.needs_managed_format() {
            self.write_legacy_proxy_settings();
        }
        self.version = if self.needs_managed_format() {
            MANAGED_CREDENTIAL_SCHEMA_VERSION
        } else {
            EXPORT_SCHEMA_VERSION
        }
        .to_owned();
    }
}

impl ConfigExport {
    /// Applies `map` to the route of every upload step in the bundle: the
    /// inline steps of each pipeline, template platform override, streamer
    /// configuration and workflow, and each upload job preset's config.
    /// Documents encoded as JSON strings are decoded first.
    pub fn map_step_routes<E>(
        &mut self,
        mut map: impl FnMut(&mut serde_json::Value) -> Result<(), E>,
    ) -> Result<(), E> {
        use srec_core::domain::step_routes::{Layout, pipeline_routes_mut, preset_route_mut};
        fn pipelines(
            documents: [&mut Option<serde_json::Value>; 3],
        ) -> impl Iterator<Item = (Layout, &mut serde_json::Value)> {
            documents
                .into_iter()
                .flatten()
                .map(|document| (Layout::Pipeline, document))
        }
        let global = &mut self.global_config;
        let mut documents: Vec<(Layout, &mut serde_json::Value)> = pipelines([
            &mut global.pipeline,
            &mut global.session_complete_pipeline,
            &mut global.paired_segment_pipeline,
        ])
        .collect();
        for template in &mut self.templates {
            documents.extend(pipelines([
                &mut template.pipeline,
                &mut template.session_complete_pipeline,
                &mut template.paired_segment_pipeline,
            ]));
            documents.extend(
                template
                    .platform_overrides
                    .as_mut()
                    .map(|overrides| (Layout::Overrides, overrides)),
            );
        }
        for platform in &mut self.platforms {
            documents.extend(pipelines([
                &mut platform.pipeline,
                &mut platform.session_complete_pipeline,
                &mut platform.paired_segment_pipeline,
            ]));
        }
        documents.extend(self.streamers.iter_mut().filter_map(|streamer| {
            streamer
                .streamer_specific_config
                .as_mut()
                .map(|config| (Layout::Config, config))
        }));
        documents.extend(self.pipeline_presets.iter_mut().filter_map(|preset| {
            preset
                .dag_definition
                .as_mut()
                .map(|definition| (Layout::Pipeline, definition))
        }));
        for (layout, document) in documents {
            *document = unwrap_json_value(std::mem::take(document));
            for route in pipeline_routes_mut(document, layout) {
                map(route)?;
            }
        }
        for preset in &mut self.job_presets {
            preset.config = unwrap_json_value(std::mem::take(&mut preset.config));
            if let Some(route) = preset_route_mut(&preset.processor, &mut preset.config) {
                map(route)?;
            }
        }
        Ok(())
    }

    /// Applies `map` to every reference to a download engine in the bundle,
    /// given the setting that holds it. A setting whose reference maps to
    /// `None` is cleared: the global default becomes the built-in engine,
    /// other settings inherit, and engine overrides lose the entry.
    pub fn map_engine_references(&mut self, mut map: impl FnMut(&str, &str) -> Option<String>) {
        let mut map = |setting: &str, reference: &str| {
            if reference.trim().is_empty() {
                Some(reference.to_owned())
            } else {
                map(setting, reference)
            }
        };
        let default = &mut self.global_config.default_download_engine;
        *default = map("the global default", default)
            .unwrap_or_else(|| GlobalConfigDbModel::default().default_download_engine);
        for platform in &mut self.platforms {
            if let Some(engine) = platform.download_engine.take() {
                platform.download_engine =
                    map(&format!("platform '{}'", platform.platform_name), &engine);
            }
        }
        for template in &mut self.templates {
            let owner = format!("template '{}'", template.name);
            if let Some(engine) = template.download_engine.take() {
                template.download_engine = map(&owner, &engine);
            }
            if let Some(overrides) = &mut template.engines_override {
                *overrides = unwrap_json_value(std::mem::take(overrides));
                if let serde_json::Value::Object(engines) = overrides {
                    let owner = format!("engine overrides of {owner}");
                    // Overrides apply by engine id, but a stale entry can hold
                    // the same engine's name. Export renames the ids, so a
                    // renamed entry replaces one that already had its new key.
                    let mut renamed = Vec::new();
                    for (engine, config) in std::mem::take(engines) {
                        match map(&owner, &engine) {
                            Some(key) if key == engine => {
                                engines.insert(key, config);
                            }
                            Some(key) => renamed.push((key, config)),
                            None => {}
                        }
                    }
                    engines.extend(renamed);
                }
            }
        }
        for streamer in &mut self.streamers {
            let Some(document) = &mut streamer.streamer_specific_config else {
                continue;
            };
            *document = unwrap_json_value(std::mem::take(document));
            let Some(fields) = document.as_object_mut() else {
                continue;
            };
            let Some(engine) = fields
                .get(ENGINE_KEY)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
            else {
                continue;
            };
            match map(&format!("streamer '{}'", streamer.name), &engine) {
                Some(mapped) => fields.insert(ENGINE_KEY.to_owned(), mapped.into()),
                None => fields.remove(ENGINE_KEY),
            };
        }
    }

    fn write_legacy_proxy_settings(&mut self) {
        let legacy =
            |route: &mut Option<BackupRoute>| route.take().and_then(|route| route.legacy_config());
        if let Some(config) = legacy(&mut self.global_config.proxy_route) {
            self.global_config.proxy_config = config;
        }
        for platform in &mut self.platforms {
            platform.proxy_config = legacy(&mut platform.proxy_route);
        }
        for template in &mut self.templates {
            template.proxy_config = legacy(&mut template.proxy_route);
        }
        for streamer in &mut self.streamers {
            if let Some(config) = legacy(&mut streamer.proxy_route) {
                let document = streamer
                    .streamer_specific_config
                    .get_or_insert_with(|| serde_json::Value::Object(Default::default()));
                if let Some(fields) = document.as_object_mut() {
                    fields.insert("proxy_config".to_owned(), config);
                }
            }
        }
    }
}

fn has_selection(value: &serde_json::Value) -> bool {
    value
        .get(SELECTION_KEY)
        .is_some_and(|policy| !policy.is_null())
}

/// Global configuration for export (excludes internal ID).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfigExport {
    pub output_folder: String,
    pub output_filename_template: String,
    pub output_file_format: String,
    pub min_segment_size_bytes: i64,
    pub max_download_duration_secs: i64,
    pub max_part_size_bytes: i64,
    pub record_danmu: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    pub max_concurrent_downloads: i32,
    pub max_concurrent_uploads: i32,
    pub streamer_check_delay_ms: i64,
    /// Proxy settings of backups without saved proxies; see [`BackupRoute`].
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub proxy_config: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_route: Option<BackupRoute>,
    pub offline_check_delay_ms: i64,
    pub offline_check_count: i32,
    pub default_download_engine: String,
    /// Absent in backups that predate the setting; resolves to auto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_extractor: Option<String>,
    pub max_concurrent_cpu_jobs: i32,
    pub max_concurrent_io_jobs: i32,
    pub job_history_retention_days: i32,
    #[serde(default = "default_notification_event_log_retention_days")]
    pub notification_event_log_retention_days: i32,
    #[serde(default)]
    pub output_retention_days: i32,
    #[serde(default)]
    pub output_retention_delete_files: bool,
    pub pipeline: Option<serde_json::Value>,
    pub session_complete_pipeline: Option<serde_json::Value>,
    pub paired_segment_pipeline: Option<serde_json::Value>,
    pub log_filter_directive: Option<String>,
    pub auto_thumbnail: bool,

    /// Maximum execution time (seconds) for a single CPU-bound pipeline job.
    #[serde(default = "default_pipeline_job_timeout_secs")]
    pub pipeline_cpu_job_timeout_secs: i64,
    /// Maximum execution time (seconds) for a single IO-bound pipeline job.
    #[serde(default = "default_pipeline_job_timeout_secs")]
    pub pipeline_io_job_timeout_secs: i64,
    /// Maximum execution time (seconds) for the `execute` processor command.
    #[serde(default = "default_pipeline_job_timeout_secs")]
    pub pipeline_execute_timeout_secs: i64,
    /// Milliseconds a queued download may wait before refetching live state.
    #[serde(default = "default_queue_freshness_threshold_ms")]
    pub queue_freshness_threshold_ms: i64,
    /// Seconds between `nvidia-smi` probes by the GPU health monitor.
    #[serde(default = "default_gpu_health_probe_interval_secs")]
    pub gpu_health_probe_interval_secs: i64,
    /// Whether the stream proxy may fetch targets on private networks.
    /// Defaults to false so backups from older versions import fail-closed.
    #[serde(default)]
    pub stream_proxy_allow_private_targets: bool,
    /// Optional externally reachable Web UI URL for notification links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

fn default_pipeline_job_timeout_secs() -> i64 {
    3600
}

fn default_queue_freshness_threshold_ms() -> i64 {
    60_000
}

fn default_gpu_health_probe_interval_secs() -> i64 {
    30
}

/// Template for export (uses name as identifier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateExport {
    pub name: String,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    /// Read only from backups written before credential profiles; import
    /// converts it into a profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookies: Option<String>,
    pub output_file_format: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub record_danmu: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    pub platform_overrides: Option<serde_json::Value>,
    pub download_retry_policy: Option<serde_json::Value>,
    pub download_engine: Option<String>,
    /// Absent in backups that predate the setting; inherits the layer above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor: Option<String>,
    pub engines_override: Option<serde_json::Value>,
    /// Proxy settings of backups without saved proxies; see [`BackupRoute`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_config: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_route: Option<BackupRoute>,
    pub stream_selection_config: Option<serde_json::Value>,
    pub pipeline: Option<serde_json::Value>,
    pub session_complete_pipeline: Option<serde_json::Value>,
    pub paired_segment_pipeline: Option<serde_json::Value>,
    #[serde(default)]
    pub streamer_check_delay_ms: Option<i64>,
    #[serde(default)]
    pub offline_check_count: Option<i32>,
    #[serde(default)]
    pub offline_check_delay_ms: Option<i64>,
}

/// Streamer for export (uses URL as identifier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamerExport {
    pub name: String,
    pub url: String,
    /// Platform name (resolved from platform_config_id).
    pub platform: String,
    /// Template name (resolved from template_config_id).
    pub template: Option<String>,
    pub priority: String,
    /// Streamer operational state (e.g. NOT_LIVE, LIVE).
    #[serde(default = "default_streamer_state")]
    pub state: String,
    /// Streamer avatar URL (if known).
    pub avatar_url: Option<String>,
    pub streamer_specific_config: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_route: Option<BackupRoute>,
    /// Associated filters.
    pub filters: Vec<FilterExport>,
}

/// Filter for export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterExport {
    pub filter_type: String,
    pub config: serde_json::Value,
}

/// Engine configuration for export (uses name as identifier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineExport {
    pub name: String,
    pub engine_type: String,
    pub config: serde_json::Value,
}

/// Platform configuration for export (uses platform_name as identifier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformExport {
    pub platform_name: String,
    /// Read only from backups written before `fetch_delay_ms` was replaced by
    /// `streamer_check_delay_ms`; import migrates positive values into
    /// `streamer_check_delay_ms` and never serializes this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_delay_ms: Option<i64>,
    /// Read only from backups written before credential profiles; import
    /// converts it into a profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookies: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_selection: Option<crate::credentials::CredentialSelection>,
    pub platform_specific_config: Option<serde_json::Value>,
    /// Proxy settings of backups without saved proxies; see [`BackupRoute`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_config: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_route: Option<BackupRoute>,
    pub record_danmu: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    pub download_engine: Option<String>,
    /// Absent in backups that predate the setting; inherits the layer above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor: Option<String>,
    pub stream_selection_config: Option<serde_json::Value>,
    pub output_file_format: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub download_retry_policy: Option<serde_json::Value>,
    pub pipeline: Option<serde_json::Value>,
    pub session_complete_pipeline: Option<serde_json::Value>,
    pub paired_segment_pipeline: Option<serde_json::Value>,
    #[serde(default)]
    pub streamer_check_delay_ms: Option<i64>,
    #[serde(default)]
    pub offline_check_count: Option<i32>,
    #[serde(default)]
    pub offline_check_delay_ms: Option<i64>,
}

impl PlatformExport {
    /// Migrate a legacy `fetch_delay_ms` into `streamer_check_delay_ms` when no
    /// explicit `streamer_check_delay_ms` is present, matching the SQLite
    /// migration (`<= 0` inherits, positive values clamp into
    /// `[MIN_OVERRIDE_CHECK_DELAY_MS, MAX_CHECK_DELAY_MS]`).
    pub fn migrate_legacy_fetch_delay(&mut self) {
        let Some(legacy) = self.fetch_delay_ms.take() else {
            return;
        };
        if self.streamer_check_delay_ms.is_none() && legacy > 0 {
            self.streamer_check_delay_ms = Some(legacy.clamp(
                crate::config::MIN_OVERRIDE_CHECK_DELAY_MS as i64,
                crate::config::MAX_CHECK_DELAY_MS as i64,
            ));
        }
    }
}

/// Notification channel for export (uses name as identifier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationChannelExport {
    pub name: String,
    pub channel_type: String,
    pub settings: serde_json::Value,
    pub subscriptions: Vec<String>,
    /// How deliveries connect; absent keeps the stored route on a merge and
    /// inherits on a replace. Releases before channel routes ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_route: Option<BackupRoute>,
}

/// Job preset configuration for export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobPresetExport {
    pub name: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub processor: String,
    pub config: serde_json::Value,
}

/// Pipeline preset configuration for export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelinePresetExport {
    pub name: String,
    pub description: Option<String>,
    pub dag_definition: Option<serde_json::Value>,
    pub pipeline_type: Option<String>,
}

/// Pipeline recipe configuration for export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRecipeExport {
    pub name: String,
    pub description: Option<String>,
    pub segment_workflow: Option<String>,
    pub paired_workflow: Option<String>,
    pub session_workflow: Option<String>,
    #[serde(default)]
    pub requires_danmu: bool,
}

/// User account for export (uses username as identifier).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserExport {
    pub id: String,
    pub username: String,
    /// Argon2id password hash (sensitive but required for full restore).
    pub password_hash: String,
    pub email: Option<String>,
    pub roles: Vec<String>,
    pub is_active: bool,
    pub must_change_password: bool,
    #[serde(default, deserialize_with = "deserialize_opt_timestamp_ms")]
    pub last_login_at: Option<i64>,
    #[serde(deserialize_with = "deserialize_timestamp_ms")]
    pub created_at: i64,
    #[serde(deserialize_with = "deserialize_timestamp_ms")]
    pub updated_at: i64,
}

// ============================================================================
// Import Data Models
// ============================================================================

/// Import mode.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    /// Merge: Update existing entities, add new ones, keep entities not in import.
    #[default]
    Merge,
    /// Replace: Delete all existing entities and import fresh.
    Replace,
}

fn default_true() -> bool {
    true
}

/// Options controlling how a configuration backup is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportOptions {
    /// Import user accounts carried by the bundle (defaults to `true`).
    #[serde(default = "default_true")]
    pub include_users: bool,
    /// Keep the current installation's global `output_folder` instead of
    /// overwriting it from the bundle (defaults to `false`).
    #[serde(default)]
    pub preserve_output_folder: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            include_users: true,
            preserve_output_folder: false,
        }
    }
}

impl ImportOptions {
    /// Whether an import with these options validates and applies `config.users`.
    pub fn imports_users(&self, config: &ConfigExport) -> bool {
        self.include_users
            && schema_version_at_least(&config.version, (0, 1, 3))
            && !config.users.is_empty()
    }
}

/// Import request with optional mode and restore options.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ImportRequest {
    /// The configuration data to import.
    pub config: ConfigExport,
    /// Import mode: "merge" (default) or "replace".
    #[serde(default)]
    pub mode: ImportMode,
    /// Whether to import user accounts from the bundle (defaults to `true`).
    #[serde(default = "default_true")]
    pub include_users: bool,
    /// Whether to keep the current installation's global `output_folder`
    /// instead of overwriting it from the bundle (defaults to `false`).
    #[serde(default)]
    pub preserve_output_folder: bool,
}

impl ImportRequest {
    /// Extract the request's restore options.
    pub fn options(&self) -> ImportOptions {
        ImportOptions {
            include_users: self.include_users,
            preserve_output_folder: self.preserve_output_folder,
        }
    }
}

/// Import result.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ImportResult {
    pub success: bool,
    pub message: String,
    /// What was applied differently from the backup, or could not be applied.
    pub warnings: Vec<String>,
    pub stats: ImportStats,
}

/// Statistics about what was imported.
#[derive(Debug, Clone, serde::Serialize, Default)]
pub struct ImportStats {
    pub templates_created: u32,
    pub templates_updated: u32,
    pub templates_deleted: u32,
    pub streamers_created: u32,
    pub streamers_updated: u32,
    pub streamers_deleted: u32,
    pub engines_created: u32,
    pub engines_updated: u32,
    pub engines_deleted: u32,
    pub platforms_updated: u32,
    pub channels_created: u32,
    pub channels_updated: u32,
    pub channels_deleted: u32,
    pub job_presets_created: u32,
    pub job_presets_updated: u32,
    pub job_presets_deleted: u32,
    pub pipeline_presets_created: u32,
    pub pipeline_presets_updated: u32,
    pub pipeline_presets_deleted: u32,
    pub pipeline_recipes_created: u32,
    pub pipeline_recipes_updated: u32,
    pub pipeline_recipes_deleted: u32,
    pub users_created: u32,
    pub users_updated: u32,
    pub users_deleted: u32,
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_schema_version_at_least() {
        let is_at_least = super::schema_version_at_least;
        assert!(is_at_least("0.1.3", (0, 1, 3)));
        assert!(is_at_least("0.1.10", (0, 1, 3)));
        assert!(!is_at_least("0.1.2", (0, 1, 3)));
        assert!(is_at_least("0.1.3-alpha.1", (0, 1, 3)));
        assert!(!is_at_least("invalid", (0, 1, 3)));
    }
}
