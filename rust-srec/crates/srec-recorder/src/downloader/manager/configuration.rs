use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tracing::{debug, warn};

use crate::Result;
#[cfg(test)]
use crate::downloader::engine::DownloadConfig;
use crate::downloader::engine::{
    DownloadEngine, EngineStartError, EngineType, FfmpegEngine, IoErrorKindSer, MesioEngine,
    StreamlinkEngine,
};
use crate::downloader::output_root_gate::{GateBlocked, probe_root_writable};
use crate::downloader::resilience::EngineKey;
use srec_core::CoreError;
use srec_sqlite::models::engine::{FfmpegEngineConfig, MesioEngineConfig, StreamlinkEngineConfig};

use super::{DownloadManager, io_error_in_chain, parse_engine_config};

/// How long an output root write test may take before the root counts as
/// unwritable, as in the startup probe; a hung mount never answers.
const OUTPUT_ROOT_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

impl DownloadManager {
    /// Prepare the output directory before starting an engine.
    #[cfg(test)]
    pub(super) async fn prepare_output_dir(
        &self,
        config: &DownloadConfig,
    ) -> std::result::Result<(), EngineStartError> {
        self.prepare_output_dir_for_path(&config.output_dir).await
    }

    /// Prepares `output_dir` and records output-root gate failures and recoveries.
    pub(crate) async fn prepare_direct_output_dir(
        &self,
        output_dir: &std::path::Path,
    ) -> Result<()> {
        if let Some(gate) = self.output_root_gate.get()
            && let Err(blocked) = gate.check(output_dir)
        {
            return Err(crate::Error::other(format!(
                "Output root {} is unwritable ({}): {}",
                blocked.root.display(),
                blocked.kind.as_str(),
                blocked.message
            )));
        }
        self.prepare_output_dir_for_path(output_dir)
            .await
            .map_err(|error| crate::Error::other(error.message))
    }

    /// Resolve a download engine suitable for direct FLV/HLS downloads.
    ///
    /// Defaults to Mesio (built-in native FLV/HLS downloader) when no engine is
    /// specified. Rejects unknown custom engine IDs and Streamlink engines.
    pub(crate) async fn resolve_direct_engine(
        &self,
        engine_id: Option<&str>,
    ) -> Result<(Arc<dyn DownloadEngine>, EngineType)> {
        let Some(raw_id) = engine_id.map(str::trim).filter(|id| !id.is_empty()) else {
            let (engine, engine_type, _) = self.resolve_engine(Some("default-mesio"), None).await?;
            if engine_type == EngineType::Mesio {
                return Ok((engine, engine_type));
            }
            let fallback = self
                .get_engine(EngineType::Mesio)
                .ok_or_else(|| crate::Error::other("Default mesio engine is not registered"))?;
            return Ok((fallback, EngineType::Mesio));
        };

        if let Ok(known_type) = raw_id.parse::<EngineType>() {
            if known_type == EngineType::Streamlink {
                return Err(crate::Error::validation(
                    "Direct FLV/HLS downloads require a Mesio or FFmpeg engine",
                ));
            }
            let engine = self.get_engine(known_type).ok_or_else(|| {
                crate::Error::other(format!("Default engine {known_type} not registered"))
            })?;
            return Ok((engine, known_type));
        }

        let Some(repo) = &self.config_repo else {
            return Err(crate::Error::not_found("engine", raw_id));
        };
        let config = repo.get_engine_config(raw_id).await?;
        let engine_type = config.engine_type.parse::<EngineType>().map_err(|_| {
            crate::Error::validation(format!("Unknown engine type: {}", config.engine_type))
        })?;
        if engine_type == EngineType::Streamlink {
            return Err(crate::Error::validation(
                "Direct FLV/HLS downloads require a Mesio or FFmpeg engine",
            ));
        }
        let (engine, resolved_type, _) = self.resolve_engine(Some(raw_id), None).await?;
        Ok((engine, resolved_type))
    }

    /// Prepares `output_dir` and records output-root gate failures and recoveries.
    pub(super) async fn prepare_output_dir_for_path(
        &self,
        output_dir: &std::path::Path,
    ) -> std::result::Result<(), EngineStartError> {
        match crate::downloader::engine::utils::ensure_output_dir(output_dir).await {
            Ok(()) => {
                if let Some(gate) = self.output_root_gate.get() {
                    gate.mark_healthy(output_dir);
                }
                Ok(())
            }
            Err(crate_err) => {
                if let Some(gate) = self.output_root_gate.get()
                    && let Some(io_err) = io_error_in_chain(&crate_err)
                {
                    gate.record_failure(output_dir, io_err);
                }
                Err(EngineStartError::from(crate_err))
            }
        }
    }

    /// Test whether the output root of the folder `template` can be written,
    /// the way a recording start would find out, without creating a recording
    /// directory or a session. A degraded root is tried at most once per gate
    /// cooldown, and a write that succeeds marks it healthy, which resumes the
    /// streamers it held back. Returns `Ok` when the root cannot be resolved
    /// from the template alone, so the recording start decides.
    pub async fn probe_output_root(&self, template: &str) -> std::result::Result<(), GateBlocked> {
        let Some(gate) = self.output_root_gate.get().cloned() else {
            return Ok(());
        };
        let Some(path) = gate.probe_path_for_template(template) else {
            return Ok(());
        };
        gate.check(&path)?;
        let probe = tokio::task::spawn_blocking({
            let gate = gate.clone();
            let path = path.clone();
            move || probe_root_writable(&path, &gate)
        });
        let error = match tokio::time::timeout(OUTPUT_ROOT_PROBE_TIMEOUT, probe).await {
            Ok(Ok(Ok(()))) => {
                gate.mark_healthy(&path);
                return Ok(());
            }
            Ok(Ok(Err(error))) => error,
            Ok(Err(_)) => std::io::Error::other("output root probe panicked"),
            Err(_) => {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "output root probe timed out")
            }
        };
        warn!(root = %path.display(), %error, "Output root is still unwritable");
        gate.record_failure(&path, &error);
        Err(GateBlocked {
            root: gate.resolve_path(&path),
            kind: IoErrorKindSer::from_io_kind(error.kind()),
            message: error.to_string(),
        })
    }

    /// Resolves an engine instance, its type, and its circuit-breaker key.
    pub(super) async fn resolve_engine(
        &self,
        engine_id: Option<&str>,
        overrides: Option<&serde_json::Value>,
    ) -> Result<(Arc<dyn DownloadEngine>, EngineType, EngineKey)> {
        let default_engine = self.config.read().default_engine;
        let target_id = engine_id.unwrap_or(default_engine.as_str());
        if overrides.is_some_and(|value| !value.is_object()) {
            return Err(crate::Error::config(
                "Engine overrides must be a JSON object",
            ));
        }
        let specific_override = overrides.and_then(|value| value.get(target_id));

        if let Some(override_config) = specific_override {
            debug!(engine_id = target_id, "Applying engine override");
            let override_hash = Self::hash_override(override_config);
            let engine_type = self.resolve_engine_type(target_id).await?;
            let key = EngineKey::with_override(engine_type, engine_id, override_hash);

            let engine: Arc<dyn DownloadEngine> = match engine_type {
                EngineType::Ffmpeg => {
                    let base = self
                        .load_engine_config_or_default::<FfmpegEngineConfig>(target_id)
                        .await?;
                    Arc::new(
                        FfmpegEngine::with_config_async(Self::apply_override(
                            base,
                            override_config,
                        )?)
                        .await,
                    )
                }
                EngineType::Streamlink => {
                    let base = self
                        .load_engine_config_or_default::<StreamlinkEngineConfig>(target_id)
                        .await?;
                    Arc::new(
                        StreamlinkEngine::with_config_async(Self::apply_override(
                            base,
                            override_config,
                        )?)
                        .await,
                    )
                }
                EngineType::Mesio => {
                    let base = self
                        .load_engine_config_or_default::<MesioEngineConfig>(target_id)
                        .await?;
                    Arc::new(
                        MesioEngine::with_config(Self::apply_override(base, override_config)?)
                            .with_native_flv_opener(Arc::new(
                                crate::downloader::bigo_native::BigoNativeFlvOpener,
                            )),
                    )
                }
            };

            return Ok((engine, engine_type, key));
        }

        if let Some(id) = engine_id {
            if let Ok(known_type) = id.parse::<EngineType>() {
                let engine = self.get_engine(known_type).ok_or_else(|| {
                    crate::Error::other(format!("Default engine {known_type} not registered"))
                })?;
                return Ok((engine, known_type, EngineKey::global(known_type)));
            }

            if let Some(repo) = &self.config_repo {
                match repo.get_engine_config(id).await {
                    Ok(config) => {
                        let engine_type =
                            config.engine_type.parse::<EngineType>().map_err(|_| {
                                crate::Error::other(format!(
                                    "Unknown engine type in config: {}",
                                    config.engine_type
                                ))
                            })?;
                        let key = EngineKey::custom(engine_type, id);
                        let engine: Arc<dyn DownloadEngine> = match engine_type {
                            EngineType::Ffmpeg => Arc::new(
                                FfmpegEngine::with_config_async(parse_engine_config(
                                    "ffmpeg",
                                    &config.config,
                                )?)
                                .await,
                            ),
                            EngineType::Streamlink => Arc::new(
                                StreamlinkEngine::with_config_async(parse_engine_config(
                                    "streamlink",
                                    &config.config,
                                )?)
                                .await,
                            ),
                            EngineType::Mesio => Arc::new(
                                MesioEngine::with_config(parse_engine_config(
                                    "mesio",
                                    &config.config,
                                )?)
                                .with_native_flv_opener(
                                    Arc::new(crate::downloader::bigo_native::BigoNativeFlvOpener),
                                ),
                            ),
                        };
                        return Ok((engine, engine_type, key));
                    }
                    Err(srec_sqlite::DbError::Core(CoreError::NotFound { .. })) => {
                        warn!(engine_id = id, "Engine config not found; using default")
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        }

        let engine = self.get_engine(default_engine).ok_or_else(|| {
            crate::Error::other(format!("Default engine {default_engine} not registered"))
        })?;
        Ok((engine, default_engine, EngineKey::global(default_engine)))
    }

    async fn load_engine_config_or_default<T>(&self, id: &str) -> Result<T>
    where
        T: DeserializeOwned + Default,
    {
        let Some(repo) = &self.config_repo else {
            return Ok(T::default());
        };

        match repo.get_engine_config(id).await {
            Ok(config) => serde_json::from_str::<T>(&config.config).map_err(|error| {
                crate::Error::config(format!(
                    "Invalid base engine configuration {id}: {:?} at line {}, column {}",
                    error.classify(),
                    error.line(),
                    error.column()
                ))
            }),
            Err(srec_sqlite::DbError::Core(CoreError::NotFound { .. })) => Ok(T::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn apply_override<T>(base: T, override_value: &serde_json::Value) -> Result<T>
    where
        T: Serialize + DeserializeOwned,
    {
        if !override_value.is_object() {
            return Err(crate::Error::config(
                "Engine override must be a JSON object",
            ));
        }
        let merged = Self::merge_config_json(&base, override_value)?;
        serde_json::from_value::<T>(merged).map_err(|error| {
            crate::Error::config(format!("Invalid engine override: {:?}", error.classify()))
        })
    }

    async fn resolve_engine_type(&self, id: &str) -> Result<EngineType> {
        if let Ok(engine_type) = id.parse::<EngineType>() {
            return Ok(engine_type);
        }

        let Some(repo) = &self.config_repo else {
            return Err(crate::Error::other(format!("Unknown engine: {id}")));
        };
        let config = repo.get_engine_config(id).await?;
        config.engine_type.parse::<EngineType>().map_err(|_| {
            crate::Error::other(format!("Unknown engine type: {}", config.engine_type))
        })
    }

    fn merge_config_json<T: Serialize>(
        base: &T,
        override_value: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let mut base_value =
            serde_json::to_value(base).map_err(|error| crate::Error::other(error.to_string()))?;
        Self::json_merge(&mut base_value, override_value);
        Ok(base_value)
    }

    fn json_merge(target: &mut serde_json::Value, patch: &serde_json::Value) {
        if let serde_json::Value::Object(patch_map) = patch {
            if !target.is_object() {
                *target = serde_json::Value::Object(serde_json::Map::new());
            }
            if let Some(target_map) = target.as_object_mut() {
                for (key, value) in patch_map {
                    if value.is_null() {
                        target_map.remove(key);
                    } else if let Some(existing) = target_map.get_mut(key) {
                        Self::json_merge(existing, value);
                    } else {
                        // Merge a key the base lacks into an empty value rather
                        // than copying it, so nested nulls ("reset to default")
                        // are removed exactly as they would be under an
                        // existing object instead of reaching deserialization.
                        let mut introduced = serde_json::Value::Null;
                        Self::json_merge(&mut introduced, value);
                        target_map.insert(key.clone(), introduced);
                    }
                }
            }
        } else {
            *target = patch.clone();
        }
    }

    fn hash_override(override_value: &serde_json::Value) -> u64 {
        use std::hash::{Hash, Hasher};

        let canonical = Self::canonicalize_json(override_value);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        canonical.to_string().hash(&mut hasher);
        hasher.finish()
    }

    fn canonicalize_json(value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                let mut canonical = serde_json::Map::with_capacity(map.len());
                for key in keys {
                    if let Some(child) = map.get(key) {
                        canonical.insert(key.clone(), Self::canonicalize_json(child));
                    }
                }
                serde_json::Value::Object(canonical)
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(Self::canonicalize_json).collect())
            }
            _ => value.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use srec_sqlite::DbError;
    use srec_sqlite::repositories::SqlxConfigRepository;

    async fn manager_with_repository() -> (DownloadManager, sqlx::SqlitePool) {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE engine_configuration (id TEXT PRIMARY KEY, name TEXT NOT NULL, engine_type TEXT NOT NULL, config TEXT NOT NULL)")
            .execute(&pool).await.unwrap();
        let manager = DownloadManager::new().with_config_repo(Arc::new(SqlxConfigRepository::new(
            pool.clone(),
            pool.clone(),
        )));
        (manager, pool)
    }

    async fn insert_config(pool: &sqlx::SqlitePool, id: &str, config: &str) {
        sqlx::query("INSERT INTO engine_configuration (id, name, engine_type, config) VALUES (?, ?, 'FFMPEG', ?)")
            .bind(id).bind(id).bind(config).execute(pool).await.unwrap();
    }

    #[tokio::test]
    async fn resolution_preserves_default_custom_override_and_missing_keys() {
        let (manager, pool) = manager_with_repository().await;
        let (_, engine_type, key) = manager.resolve_engine(None, None).await.unwrap();
        assert_eq!(key, EngineKey::global(engine_type));
        let (_, missing_type, missing_key) = manager
            .resolve_engine(Some("missing-custom"), None)
            .await
            .unwrap();
        assert_eq!(missing_type, engine_type);
        assert_eq!(missing_key, key);

        let dir = tempfile::tempdir().unwrap();
        let config = serde_json::json!({"binary_path": dir.path().join("missing-ffmpeg")});
        insert_config(&pool, "custom", &config.to_string()).await;
        let (engine, resolved, key) = manager.resolve_engine(Some("custom"), None).await.unwrap();
        assert_eq!(resolved, EngineType::Ffmpeg);
        assert_eq!(key, EngineKey::custom(EngineType::Ffmpeg, "custom"));
        assert!(!engine.is_available());

        let override_value = serde_json::json!({"timeout_secs": 7});
        let overrides = serde_json::json!({"custom": override_value});
        let (engine, resolved, key) = manager
            .resolve_engine(Some("custom"), Some(&overrides))
            .await
            .unwrap();
        assert_eq!(resolved, EngineType::Ffmpeg);
        assert_eq!(
            key,
            EngineKey::with_override(
                EngineType::Ffmpeg,
                Some("custom"),
                DownloadManager::hash_override(&override_value)
            )
        );
        assert!(
            !engine.is_available(),
            "override retains configured executable"
        );
        let global_override = serde_json::json!({"FFMPEG": config});
        let (_, resolved, _) = manager
            .resolve_engine(Some("FFMPEG"), Some(&global_override))
            .await
            .unwrap();
        assert_eq!(
            resolved,
            EngineType::Ffmpeg,
            "missing built-in config uses its typed defaults"
        );
    }

    /// Anything but a missing row fails the resolution instead of falling back
    /// to the default engine configuration.
    #[tokio::test]
    async fn resolution_errors_fail_instead_of_falling_back_to_defaults() {
        let (manager, pool) = manager_with_repository().await;
        insert_config(&pool, "malformed", "{").await;
        assert!(
            manager
                .resolve_engine(Some("malformed"), None)
                .await
                .is_err()
        );
        let override_value = serde_json::json!({"malformed": {"timeout_secs": 7}});
        assert!(
            manager
                .resolve_engine(Some("malformed"), Some(&override_value))
                .await
                .is_err()
        );
        for overrides in [
            serde_json::json!([]),
            serde_json::json!({"FFMPEG": []}),
            serde_json::json!({"FFMPEG": {"timeout_secs": "private-token"}}),
            serde_json::json!({"FFMPEG": {"binary_path": 42}}),
        ] {
            let error = match manager
                .resolve_engine(Some("FFMPEG"), Some(&overrides))
                .await
            {
                Ok(_) => panic!("invalid override was accepted"),
                Err(error) => error,
            };
            assert!(!error.to_string().contains("private-token"));
        }

        // A repository error other than a missing row.
        sqlx::query("DROP TABLE engine_configuration")
            .execute(&pool)
            .await
            .unwrap();
        let overrides = serde_json::json!({"FFMPEG": {"timeout_secs": 7}});
        for (id, overrides) in [("custom", None), ("FFMPEG", Some(&overrides))] {
            let result = manager.resolve_engine(Some(id), overrides).await;
            assert!(
                matches!(
                    result,
                    Err(crate::Error::Db(DbError::DatabaseSqlx(
                        sqlx::Error::Database(_)
                    )))
                ),
                "{id}"
            );
        }
        assert!(
            manager.resolve_engine(None, None).await.is_ok(),
            "unspecified engine does not require repository lookup"
        );
    }

    #[test]
    fn mesio_dash_overrides_merge_field_by_field() {
        use srec_sqlite::models::engine::{MesioDashConfig, MesioDashVideoQuality};

        // No stored DASH settings: the override fills the rest with defaults.
        let partial = DownloadManager::apply_override(
            MesioEngineConfig::default(),
            &serde_json::json!({"fix_dash": false, "dash": {"include_audio": false}}),
        )
        .unwrap();
        assert!(!partial.fix_dash);
        assert!(partial.fix_hls);
        let dash = partial.dash.unwrap();
        assert!(!dash.include_audio);
        assert_eq!(
            dash.download_concurrency,
            MesioDashConfig::default().download_concurrency
        );

        // Stored DASH settings: only the overridden fields change.
        let base = MesioEngineConfig {
            dash: Some(MesioDashConfig {
                download_concurrency: 2,
                audio_language: Some("en".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let merged = DownloadManager::apply_override(
            base.clone(),
            &serde_json::json!({"dash": {
                "video_quality": {"type": "max_height", "height": 720},
                "audio_language": null
            }}),
        )
        .unwrap();
        let dash = merged.dash.unwrap();
        assert_eq!(
            dash.video_quality,
            MesioDashVideoQuality::MaxHeight { height: 720 }
        );
        assert_eq!(dash.download_concurrency, 2);
        assert_eq!(dash.audio_language, None);

        // `null` clears the stored DASH settings back to the defaults.
        let cleared =
            DownloadManager::apply_override(base, &serde_json::json!({"dash": null})).unwrap();
        assert!(cleared.dash.is_none());
    }

    #[test]
    fn nested_resets_apply_when_the_base_has_no_such_object() {
        use srec_sqlite::models::engine::MesioDashConfig;

        // A default engine stores no `dash` object; per-field resets in the
        // override must still mean "default", not reach deserialization.
        let merged = DownloadManager::apply_override(
            MesioEngineConfig::default(),
            &serde_json::json!({"dash": {
                "include_video": null,
                "include_audio": false,
                "video_quality": null,
                "live_start": {"type": "delay", "delay_ms": 4000, "unknown": null}
            }}),
        )
        .unwrap();
        let dash = merged.dash.unwrap();
        assert_eq!(dash.include_video, MesioDashConfig::default().include_video);
        assert!(!dash.include_audio);
        assert_eq!(dash.video_quality, MesioDashConfig::default().video_quality);

        // Non-object values introduced by an override are copied unchanged.
        let mut target = serde_json::json!({"a": 1});
        DownloadManager::json_merge(
            &mut target,
            &serde_json::json!({"b": [1, null], "c": "x", "d": {"e": null, "f": 2}}),
        );
        assert_eq!(
            target,
            serde_json::json!({"a": 1, "b": [1, null], "c": "x", "d": {"f": 2}})
        );
    }
}
