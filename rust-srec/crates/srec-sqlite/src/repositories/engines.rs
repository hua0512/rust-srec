//! References from stored settings to download engine configurations.
//!
//! Settings store an engine's id, or the name of an engine type such as
//! `mesio` for the built-in engine with default settings. The recorder looks
//! nothing else up, so writes turn an engine's name into its id here.
//!
//! Every function takes a connection whose transaction the caller owns, so a
//! reference is checked in the transaction that stores it.

use sqlx::SqliteConnection;

use crate::{DbError as Error, DbResult as Result};
use srec_core::CoreError;
use srec_core::domain::engine_config::EngineType;
use srec_core::domain::step_routes::{StepUser, StepUserKind};

/// The key a streamer's configuration document carries its engine under.
pub const ENGINE_KEY: &str = "download_engine";

/// The setting that holds an engine reference.
#[derive(Debug, Clone, Copy)]
pub(super) enum EngineSetting<'a> {
    Global,
    Platform(&'a str),
    Template(&'a str),
    Streamer(&'a str),
}

/// What settings store for `reference`: an engine type name or an engine id
/// as given, or the id of the engine called `reference`. `None` when no
/// engine matches.
pub async fn resolve_reference(
    connection: &mut SqliteConnection,
    reference: &str,
) -> Result<Option<String>> {
    if reference.parse::<EngineType>().is_ok() {
        return Ok(Some(reference.to_owned()));
    }
    Ok(sqlx::query_scalar(
        "SELECT id FROM engine_configuration WHERE id = ?1 OR name = ?1 ORDER BY id = ?1 DESC LIMIT 1",
    )
    .bind(reference)
    .fetch_optional(connection)
    .await?)
}

/// [`resolve_reference`] for a value about to be written to `setting`. A
/// value that matches no engine is refused unless `setting` already holds it,
/// so settings that still name a deleted engine stay editable.
pub(super) async fn writable_reference(
    connection: &mut SqliteConnection,
    setting: EngineSetting<'_>,
    reference: &str,
) -> Result<String> {
    if reference.trim().is_empty() {
        return Ok(reference.to_owned());
    }
    if let Some(stored) = resolve_reference(connection, reference).await? {
        return Ok(stored);
    }
    if stored_reference(connection, setting).await?.as_deref() == Some(reference) {
        return Ok(reference.to_owned());
    }
    Err(Error::validation(format!(
        "Download engine '{reference}' does not exist"
    )))
}

/// [`writable_reference`] for an optional setting.
pub(super) async fn writable_optional(
    connection: &mut SqliteConnection,
    setting: EngineSetting<'_>,
    reference: Option<&str>,
) -> Result<Option<String>> {
    match reference {
        Some(reference) => writable_reference(connection, setting, reference)
            .await
            .map(Some),
        None => Ok(None),
    }
}

/// [`writable_reference`] for the engine a streamer's configuration document
/// names, rewriting the document only when the stored value differs.
pub(super) async fn write_document_reference(
    connection: &mut SqliteConnection,
    streamer_id: &str,
    document: &mut Option<String>,
) -> Result<()> {
    let Some(mut fields) = document
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
    else {
        return Ok(());
    };
    let Some(engine) = fields.get_mut(ENGINE_KEY) else {
        return Ok(());
    };
    let Some(reference) = engine.as_str() else {
        return Ok(());
    };
    let stored =
        writable_reference(connection, EngineSetting::Streamer(streamer_id), reference).await?;
    if stored != reference {
        *engine = stored.into();
        *document = Some(fields.to_string());
    }
    Ok(())
}

/// Template engine overrides with every key that is an engine's name replaced
/// by its id. Other keys stay as written: an override of a missing engine has
/// no effect.
pub(super) async fn writable_overrides(
    connection: &mut SqliteConnection,
    overrides: Option<&str>,
) -> Result<Option<String>> {
    let Some(text) = overrides else {
        return Ok(None);
    };
    let Ok(serde_json::Value::Object(mut engines)) = serde_json::from_str(text) else {
        return Ok(Some(text.to_owned()));
    };
    let mut changed = false;
    for key in engines.keys().cloned().collect::<Vec<_>>() {
        let Some(id) = resolve_reference(connection, &key).await? else {
            continue;
        };
        // The recorder reads the override keyed by the id, so it wins.
        if id != key
            && !engines.contains_key(&id)
            && let Some(value) = engines.remove(&key)
        {
            engines.insert(id, value);
            changed = true;
        }
    }
    Ok(Some(if changed {
        serde_json::Value::Object(engines).to_string()
    } else {
        text.to_owned()
    }))
}

async fn stored_reference(
    connection: &mut SqliteConnection,
    setting: EngineSetting<'_>,
) -> Result<Option<String>> {
    let (query, id) = match setting {
        EngineSetting::Global => ("SELECT default_download_engine FROM global_config", ""),
        EngineSetting::Platform(id) => (
            "SELECT download_engine FROM platform_config WHERE id = ?",
            id,
        ),
        EngineSetting::Template(id) => (
            "SELECT download_engine FROM template_config WHERE id = ?",
            id,
        ),
        EngineSetting::Streamer(id) => (
            "SELECT CASE WHEN json_valid(streamer_specific_config) \
             THEN streamer_specific_config ->> '$.download_engine' END \
             FROM streamers WHERE id = ?",
            id,
        ),
    };
    let mut query = sqlx::query_scalar::<_, Option<String>>(query);
    if !id.is_empty() {
        query = query.bind(id);
    }
    Ok(query.fetch_optional(connection).await?.flatten())
}

/// The settings that use the engine `id`, ordered by kind, then name.
/// Templates and streamers being removed start no more downloads, so they do
/// not count.
pub async fn engine_users(connection: &mut SqliteConnection, id: &str) -> Result<Vec<StepUser>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT 'global', '', '' FROM global_config WHERE default_download_engine = ?1 \
         UNION ALL SELECT 'platform', id, platform_name FROM platform_config WHERE download_engine = ?1 \
         UNION ALL SELECT 'template', id, name FROM template_config \
         WHERE (download_engine = ?1 OR EXISTS( \
             SELECT 1 FROM json_each(CASE WHEN json_valid(engines_override) THEN engines_override ELSE '{}' END) WHERE key = ?1)) \
         AND NOT EXISTS(SELECT 1 FROM retirement_config_deletions r WHERE r.kind = 'template' AND r.config_id = template_config.id) \
         UNION ALL SELECT 'streamer', id, name FROM streamers \
         WHERE deleted_at IS NULL \
         AND CASE WHEN json_valid(streamer_specific_config) THEN streamer_specific_config ->> '$.download_engine' END = ?1 \
         ORDER BY 1, 3, 2",
    )
    .bind(id)
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|(kind, id, name)| {
            let kind = StepUserKind::parse(&kind).ok_or_else(|| {
                sqlx::Error::Decode(format!("unknown engine user kind: {kind:?}").into())
            })?;
            Ok(StepUser {
                kind,
                id,
                name,
                removing: false,
            })
        })
        .collect()
}

/// Fail with [`CoreError::EngineInUse`] while a setting uses the engine `id`.
pub(super) async fn ensure_unused(connection: &mut SqliteConnection, id: &str) -> Result<()> {
    let users = engine_users(connection, id).await?;
    if users.is_empty() {
        return Ok(());
    }
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM engine_configuration WHERE id = ?")
            .bind(id)
            .fetch_optional(connection)
            .await?;
    let Some(name) = name else {
        return Ok(());
    };
    Err(Error::Core(CoreError::EngineInUse { name, users }))
}
