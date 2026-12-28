use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use sqlx::SqlitePool;
use srec_core::CoreError;
use srec_sqlite::DbError;

mod engines;
mod global_platforms;
mod notifications_users;
mod presets_templates;
mod profiles;
mod proxies;
mod snapshot;
mod streamers;
#[cfg(test)]
mod tests;

use self::global_platforms::{apply_engines, apply_platforms, global_model};
use self::notifications_users::apply_notification_channels;
use self::presets_templates::{
    apply_job_presets, apply_pipeline_presets, apply_pipeline_recipes, apply_templates,
    delete_omitted_presets, delete_omitted_recipes, delete_unimported_templates,
    repair_shipped_presets,
};
pub(super) use self::profiles::export_profiles;
use self::snapshot::{ImportSnapshot, validate_import, validate_unique};
use self::streamers::{ImportedScopes, StreamerImportDiff, apply_streamers};
use crate::config::ConfigService;
use crate::config::backup::{ConfigExport, ImportMode, ImportOptions, ImportStats, UserExport};
use crate::database::repositories::config::{
    SqlxConfigRepository, import_global as persist_global,
};
use crate::database::repositories::proxies::RouteOwner;
use crate::database::repositories::streamer::SqlxStreamerRepository;
use crate::notification::NotificationService;
use crate::recorder::{ActorRegistry, OBSERVE_RETIREMENT};
use crate::streamer::StreamerManager;
use crate::streamer::state_store::{StateChange, StatePublication};

type RuntimeConfigService = ConfigService<SqlxConfigRepository, SqlxStreamerRepository>;
type RuntimeStreamerManager = StreamerManager<SqlxStreamerRepository>;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ConfigurationImportError {
    #[error("{0}")]
    Validation(String),
    /// A route names a saved proxy that neither the bundle nor the
    /// installation has.
    #[error(transparent)]
    MissingProxy(crate::proxies::ProxyError),
    #[error("configuration import database operation failed: {0}")]
    Database(#[from] sqlx::Error),
}

pub(crate) struct ConfigurationImportOutcome {
    pub stats: ImportStats,
    pub warnings: Vec<String>,
}

impl From<crate::Error> for ConfigurationImportError {
    fn from(error: crate::Error) -> Self {
        match error {
            crate::Error::Db(DbError::DatabaseSqlx(error)) => Self::Database(error),
            error => Self::Database(sqlx::Error::Protocol(error.to_string())),
        }
    }
}

impl From<srec_sqlite::DbError> for ConfigurationImportError {
    fn from(error: srec_sqlite::DbError) -> Self {
        Self::from(crate::Error::from(error))
    }
}

impl From<srec_core::CoreError> for ConfigurationImportError {
    fn from(error: srec_core::CoreError) -> Self {
        Self::from(crate::Error::from(error))
    }
}

impl From<srec_recorder::RecorderError> for ConfigurationImportError {
    fn from(error: srec_recorder::RecorderError) -> Self {
        Self::from(crate::Error::from(error))
    }
}

struct CommittedImport {
    stats: ImportStats,
    streamers: StreamerImportDiff,
    moved_proxies: Vec<String>,
    warnings: Vec<String>,
    retained_definitions: i64,
    credential_retirement_streamers: Vec<String>,
}

/// Single-connection transactional hook for user import validation, user
/// persistence, and auth session/refresh-token invalidation.
///
/// Injected from the top-level application composition layer so `services`
/// keeps zero dependency on the API auth store while committing user changes
/// and token invalidation in the same SQLite transaction as configuration
/// writes.
#[async_trait::async_trait]
pub(crate) trait AuthImportTxPort: Send + Sync {
    /// Validate imported user credentials (such as PHC password hash format)
    /// prior to opening the import transaction.
    fn validate_user_exports(&self, users: &[UserExport]) -> Result<(), ConfigurationImportError>;

    /// Validate imported user IDs and emails against persisted `users` rows
    /// inside `tx` before any configuration table is modified.
    async fn validate_users_tx(
        &self,
        tx: &mut sqlx::SqliteConnection,
        users: &[UserExport],
        include_users: bool,
        mode: ImportMode,
    ) -> Result<(), ConfigurationImportError>;

    /// Persist imported users (when `include_users` is true) and invalidate
    /// all auth sessions and refresh tokens inside `tx`.
    async fn apply_auth_import_tx(
        &self,
        tx: &mut sqlx::SqliteConnection,
        users: &[UserExport],
        include_users: bool,
        mode: ImportMode,
        stats: &mut ImportStats,
    ) -> Result<(), ConfigurationImportError>;
}

#[derive(Clone)]
pub(crate) struct ConfigurationImportService {
    write_pool: SqlitePool,
    admission: Arc<tokio::sync::Semaphore>,
    config_service: Arc<RuntimeConfigService>,
    streamer_manager: Arc<RuntimeStreamerManager>,
    notification_service: Arc<NotificationService>,
    actor_registry: Arc<ActorRegistry>,
    /// Platform throttles, kept per route; an imported proxy that reaches
    /// another exit drops the old exit's.
    admission_backoff: Arc<crate::credentials::PlatformAdmission>,
    auth_import: Arc<dyn AuthImportTxPort>,
    /// Explicit `RUST_SREC_OUTPUT_ROOTS` boundaries enforced on imported output
    /// folders when non-empty.
    configured_output_roots: Vec<PathBuf>,
}

impl ConfigurationImportService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        write_pool: SqlitePool,
        config_service: Arc<RuntimeConfigService>,
        streamer_manager: Arc<RuntimeStreamerManager>,
        notification_service: Arc<NotificationService>,
        actor_registry: Arc<ActorRegistry>,
        admission_backoff: Arc<crate::credentials::PlatformAdmission>,
        auth_import: Arc<dyn AuthImportTxPort>,
        configured_output_roots: Vec<PathBuf>,
    ) -> Self {
        Self {
            write_pool,
            admission: Arc::new(tokio::sync::Semaphore::new(1)),
            config_service,
            streamer_manager,
            notification_service,
            actor_registry,
            admission_backoff,
            auth_import,
            configured_output_roots,
        }
    }

    pub async fn import_with_post_commit(
        &self,
        mut config: ConfigExport,
        mode: ImportMode,
        options: ImportOptions,
        on_users_committed: Option<Box<dyn FnOnce() + Send + 'static>>,
    ) -> Result<ConfigurationImportOutcome, ConfigurationImportError> {
        let include_users = options.imports_users(&config);
        validate_import(&config, mode, options, &self.configured_output_roots)?;
        if include_users {
            self.auth_import.validate_user_exports(&config.users)?;
        }

        let state = self.streamer_manager.committed_state().ok_or_else(|| {
            ConfigurationImportError::from(crate::Error::config(
                "Import requires the committed streamer state owner",
            ))
        })?;
        state.writer.require_serialized()?;
        state.writer.require_same_pool(&self.write_pool)?;
        let permit = self
            .admission
            .clone()
            .acquire_owned()
            .await
            .map_err(|error| {
                ConfigurationImportError::from(crate::Error::other(error.to_string()))
            })?;
        let cache = state.cache.clone();
        let config_service = self.config_service.clone();
        let auth_import = self.auth_import.clone();
        let service = self.clone();
        state
            .writer
            .transaction_with_completion(
                "configuration import",
                move |tx| {
                    Box::pin(async move {
                        let snapshot = ImportSnapshot::load(tx).await?;
                        snapshot.upgrade_bundle(&mut config, mode)?;
                        snapshot.validate_references(&config, mode)?;
                        auth_import
                            .validate_users_tx(tx, &config.users, include_users, mode)
                            .await?;
                        let AppliedImport {
                            stats,
                            streamers,
                            moved_proxies,
                            warnings,
                        } = apply_import(
                            tx,
                            &snapshot,
                            &config,
                            mode,
                            options,
                            auth_import.as_ref(),
                        )
                        .await?;
                        let retained_definitions =
                            sqlx::query_scalar("SELECT COUNT(*) FROM retirement_config_deletions")
                                .fetch_one(&mut *tx)
                                .await?;
                        let credential_retirement_streamers = sqlx::query_scalar("SELECT DISTINCT s.streamer_id FROM live_sessions s JOIN retirement_credential_profiles r ON json_extract(s.credential_binding, '$.identity.profile_id') = r.profile_id WHERE s.end_time IS NULL AND s.streamer_id IS NOT NULL")
                            .fetch_all(&mut *tx).await?;
                        Ok(CommittedImport {
                            stats,
                            streamers,
                            moved_proxies,
                            warnings,
                            retained_definitions,
                            credential_retirement_streamers,
                        })
                    })
                },
                move |committed| {
                    cache.apply(
                        &StateChange {
                            value: (),
                            rows: committed.streamers.rows.clone(),
                            removed: Vec::new(),
                            reconfigured: Vec::new(),
                        },
                        StatePublication::Silent,
                    );
                    config_service.invalidate_import_caches();
                    if let Some(callback) = on_users_committed {
                        callback();
                    }
                },
                move |committed| {
                    Box::pin(async move {
                        let _permit = permit;
                        service.finish_import(committed).await
                    })
                },
            )
            .await
    }

    async fn finish_import(
        &self,
        committed: CommittedImport,
    ) -> Result<ConfigurationImportOutcome, ConfigurationImportError> {
        let CommittedImport {
            stats,
            streamers,
            moved_proxies,
            mut warnings,
            retained_definitions,
            credential_retirement_streamers,
        } = committed;

        for id in moved_proxies {
            self.admission_backoff
                .clear_route(&crate::proxies::RouteKey::Proxy { id });
        }

        if retained_definitions > 0 {
            warnings.push(format!(
                "{retained_definitions} omitted templates or presets remain available until recording post-processing finishes"
            ));
        }

        for streamer_id in &streamers.marked_deleted {
            self.streamer_manager.publish_imported(
                streamer_id,
                streamers.state_changed.contains(streamer_id),
                false,
            );
        }

        for streamer_id in &streamers.upserted {
            self.streamer_manager.publish_imported(
                streamer_id,
                streamers.state_changed.contains(streamer_id),
                true,
            );
        }

        self.config_service.notify_import_committed();

        if let Some(committed_state) = self.streamer_manager.committed_state() {
            let mut updated_streamers =
                Vec::with_capacity(streamers.marked_deleted.len() + streamers.upserted.len());
            updated_streamers.extend(streamers.marked_deleted.iter().cloned());
            updated_streamers.extend(streamers.upserted.iter().cloned());
            committed_state
                .notify_post_publication(crate::recorder::PostPublicationChangeSet {
                    updated_streamers,
                    removed_streamers: Vec::new(),
                    reconfigured_streamers: streamers.upserted.clone(),
                    outbox_enqueued: false,
                })
                .await;
        }

        for streamer_id in credential_retirement_streamers {
            self.actor_registry
                .settle_credential_retirement(&streamer_id)
                .await;
        }
        let reaped = async {
            let mut transaction = crate::database::begin_immediate(&self.write_pool).await?;
            crate::database::repositories::config_retirement::reap_retired_profiles(
                &mut transaction,
            )
            .await?;
            transaction.commit().await
        }
        .await;
        if let Err(error) = reaped {
            warnings.push(format!("credential retirement cleanup deferred: {error}"));
        }

        for streamer_id in &streamers.marked_deleted {
            let name = self
                .streamer_manager
                .get_streamer(streamer_id)
                .map(|metadata| metadata.name)
                .unwrap_or_default();
            if let Err(error) = self
                .actor_registry
                .retire_and_reap(streamer_id, &name, OBSERVE_RETIREMENT)
                .await
            {
                warnings.push(format!("streamer '{streamer_id}' removal failed: {error}"));
            }
        }

        if let Err(error) = self.notification_service.reload_from_db().await {
            warnings.push(format!("notification runtime reload failed: {error}"));
        }
        Ok(ConfigurationImportOutcome { stats, warnings })
    }
}

fn validation_error(message: impl Into<String>) -> ConfigurationImportError {
    ConfigurationImportError::Validation(message.into())
}

/// Database failures stay database errors; anything else rejects the bundle.
fn write_error(error: impl Into<crate::Error>) -> ConfigurationImportError {
    match error.into() {
        crate::Error::Db(DbError::DatabaseSqlx(error)) => ConfigurationImportError::Database(error),
        crate::Error::Core(CoreError::Proxy(error @ crate::proxies::ProxyError::Missing(_))) => {
            ConfigurationImportError::MissingProxy(error)
        }
        error => validation_error(error.to_string()),
    }
}

/// A bundle the import rejects as invalid becomes a validation error. Every
/// other failure, such as IO or a database error, stays a server fault.
fn bundle_error(error: impl Into<crate::Error>) -> ConfigurationImportError {
    match error.into() {
        crate::Error::Core(CoreError::Validation(message)) => validation_error(message),
        error => error.into(),
    }
}

fn validation<T>(message: impl Into<String>) -> Result<T, ConfigurationImportError> {
    Err(validation_error(message))
}

fn db_json(value: serde_json::Value) -> String {
    crate::config::backup::json_value_to_db_string(value)
}

#[derive(Default)]
struct ImportChanges {
    stats: ImportStats,
    streamers: StreamerImportDiff,
}

#[derive(Debug)]
struct AppliedImport {
    stats: ImportStats,
    streamers: StreamerImportDiff,
    moved_proxies: Vec<String>,
    warnings: Vec<String>,
}

async fn apply_import(
    tx: &mut sqlx::SqliteConnection,
    snapshot: &ImportSnapshot,
    config: &ConfigExport,
    mode: ImportMode,
    options: ImportOptions,
    auth_import: &dyn AuthImportTxPort,
) -> Result<AppliedImport, ConfigurationImportError> {
    let replace = mode == ImportMode::Replace;
    let mut changes = ImportChanges::default();

    let imported_proxies = proxies::upsert(tx, config).await?;
    let mut config = imported_proxies.store_step_routes(config)?;
    apply_engines(tx, snapshot, &config, replace, &mut changes.stats).await?;
    let mut warnings = engines::store_references(tx, &mut config).await?;
    let config = &config;
    let global = global_model(&snapshot.global, config, options.preserve_output_folder);
    persist_global(tx, &global).await.map_err(write_error)?;
    imported_proxies
        .write_route(
            tx,
            &RouteOwner::Global,
            config.global_config.proxy_route.as_ref(),
            replace,
        )
        .await?;

    let platform_ids: HashMap<String, String> = snapshot
        .platforms
        .iter()
        .map(|(name, model)| (name.clone(), model.id.clone()))
        .collect();
    profiles::upsert(tx, config, &platform_ids, &imported_proxies, replace).await?;
    let template_ids = apply_templates(
        tx,
        snapshot,
        config,
        replace,
        &imported_proxies,
        &mut changes.stats,
    )
    .await?;
    apply_platforms(
        tx,
        snapshot,
        config,
        replace,
        &imported_proxies,
        &mut changes.stats,
    )
    .await?;
    apply_streamers(
        tx,
        snapshot,
        config,
        replace,
        &ImportedScopes {
            templates: &template_ids,
            platforms: &platform_ids,
            proxies: &imported_proxies,
        },
        &mut changes,
    )
    .await?;
    delete_unimported_templates(tx, snapshot, config, replace, &mut changes.stats).await?;
    profiles::retire_omitted(tx, config, mode).await?;
    profiles::write_sites(tx, config, replace).await?;
    apply_notification_channels(
        tx,
        snapshot,
        config,
        replace,
        &imported_proxies,
        &mut changes.stats,
    )
    .await?;
    apply_job_presets(tx, snapshot, config, &mut changes.stats).await?;
    apply_pipeline_presets(tx, snapshot, config, &mut changes.stats).await?;
    apply_pipeline_recipes(tx, snapshot, config, &mut changes.stats).await?;
    if replace {
        delete_omitted_recipes(tx, snapshot, config, &mut changes.stats).await?;
        warnings.extend(delete_omitted_presets(tx, snapshot, config, &mut changes.stats).await?);
    }
    repair_shipped_presets(tx).await?;
    proxies::delete_omitted(tx, config, mode).await?;
    auth_import
        .apply_auth_import_tx(
            tx,
            &config.users,
            options.imports_users(config),
            mode,
            &mut changes.stats,
        )
        .await?;

    Ok(AppliedImport {
        stats: changes.stats,
        streamers: changes.streamers,
        moved_proxies: imported_proxies.moved,
        warnings,
    })
}
