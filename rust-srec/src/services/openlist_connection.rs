//! Database-backed [`ConnectionStore`] for the saved AList/OpenList connection.

use std::sync::Arc;

use async_trait::async_trait;
use srec_core::{CoreError, CoreResult};
use srec_processors::openlist::{CREDENTIAL_TOOL, Connection, ConnectionStore};

use crate::database::models::ToolCredentialDbModel;
use crate::database::repositories::ToolCredentialRepository;

/// `tool_credentials.account_key` of the one saved connection.
const ACCOUNT_KEY: &str = "";

/// Production [`ConnectionStore`]: one `tool_credentials` row under
/// [`CREDENTIAL_TOOL`] whose payload is the [`Connection`] as JSON.
pub struct StoredConnection {
    repository: Arc<dyn ToolCredentialRepository>,
}

impl StoredConnection {
    pub fn new(repository: Arc<dyn ToolCredentialRepository>) -> Self {
        Self { repository }
    }
}

#[async_trait]
impl ConnectionStore for StoredConnection {
    async fn load(&self) -> CoreResult<Option<Connection>> {
        let Some(row) = self.repository.get(CREDENTIAL_TOOL, ACCOUNT_KEY).await? else {
            return Ok(None);
        };
        serde_json::from_str(&row.payload).map(Some).map_err(|error| {
            // serde's messages can quote the stored value, which holds the
            // API token, so only the error's position goes into the message.
            CoreError::Configuration(format!(
                "The saved AList/OpenList connection cannot be read ({:?} error at line {}, column {}); connect the server again",
                error.classify(),
                error.line(),
                error.column(),
            ))
        })
    }

    async fn save(&self, connection: &Connection) -> CoreResult<()> {
        let payload = serde_json::to_string(connection).map_err(|_| {
            CoreError::Other("The AList/OpenList connection could not be encoded".to_owned())
        })?;
        let now_ms = jiff::Timestamp::now().as_millisecond();
        self.repository
            .upsert(&ToolCredentialDbModel {
                tool: CREDENTIAL_TOOL.to_owned(),
                account_key: ACCOUNT_KEY.to_owned(),
                payload,
                created_at: now_ms,
                updated_at: now_ms,
            })
            .await?;
        Ok(())
    }

    async fn clear(&self) -> CoreResult<()> {
        self.repository.delete(CREDENTIAL_TOOL, ACCOUNT_KEY).await?;
        Ok(())
    }
}
