//! Engines are named in backups and stored by id, and an import gives the
//! engines it creates new ids. Older backups name the global default and hold
//! the exporting installation's ids everywhere else, so an id resolves only
//! where that engine still exists.

use std::collections::{HashMap, HashSet};

use crate::config::backup::ConfigExport;
use crate::database::models::EngineType;

use super::ConfigurationImportError;

/// Replaces the engine references of `config` with what settings store, once
/// the bundle's engines are written. A reference to an engine that does not
/// exist is cleared, so the setting falls back visibly instead of holding a
/// value the recorder cannot use; the returned warnings name each one.
pub(super) async fn store_references(
    tx: &mut sqlx::SqliteConnection,
    config: &mut ConfigExport,
) -> Result<Vec<String>, ConfigurationImportError> {
    let engines: Vec<(String, String)> =
        sqlx::query_as("SELECT name, id FROM engine_configuration")
            .fetch_all(tx)
            .await?;
    let ids: HashSet<String> = engines.iter().map(|(_, id)| id.clone()).collect();
    let by_name: HashMap<String, String> = engines.into_iter().collect();
    let mut warnings = Vec::new();
    config.map_engine_references(|setting, reference| {
        if reference.parse::<EngineType>().is_ok() {
            return Some(reference.to_owned());
        }
        if let Some(id) = by_name.get(reference) {
            return Some(id.clone());
        }
        if ids.contains(reference) {
            return Some(reference.to_owned());
        }
        warnings.push(format!(
            "download engine '{reference}' used by {setting} is not in the backup or this installation, so that setting was reset"
        ));
        None
    });
    Ok(warnings)
}
