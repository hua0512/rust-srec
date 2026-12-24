//! Job Preset database models.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use srec_core::utils::json::{self, JsonContext};

/// Valid processor types for presets.
pub const VALID_PROCESSORS: &[&str] = &[
    "remux",
    "merge",
    "rclone",
    "rship",
    "baidupcs",
    "aliyunpan",
    "clouddrive2",
    "thumbnail",
    "execute",
    "audio_extract",
    "compression",
    "copy_move",
    "strm",
    "delete",
    "metadata",
    "danmaku_factory",
    "ass_burnin",
];

/// Valid preset categories.
pub const VALID_CATEGORIES: &[&str] = &[
    "remux",       // Container format conversion (no re-encoding)
    "compression", // Re-encoding/transcoding
    "thumbnail",   // Image/preview generation
    "audio",       // Audio extraction
    "archive",     // Archiving/compression
    "upload",      // Cloud upload (rclone)
    "cleanup",     // File deletion
    "file_ops",    // Copy/move operations
    "custom",      // Custom execute commands
    "metadata",    // Metadata operations
    "danmu",       // Danmu/danmaku processing
    "subtitle",    // Subtitle conversion/rendering
];

/// Job Preset configuration.
///
/// Represents a reusable, named configuration for a specific processor.
/// Used in pipeline definitions to simplify configuration and promote reuse.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct JobPreset {
    /// Unique identifier (UUID).
    pub id: String,
    /// Unique name of the preset (e.g., "hq_remux", "fast_upload").
    pub name: String,
    /// Optional description of what this preset does.
    #[sqlx(default)]
    pub description: Option<String>,
    /// Category for organizing presets (e.g., "remux", "compression", "thumbnail").
    #[sqlx(default)]
    pub category: Option<String>,
    /// Processor type this preset applies to (e.g., "remux", "upload").
    pub processor: String,
    /// JSON blob for the processor configuration.
    /// This corresponds to the `config` field in `ProcessorInput`.
    pub config: String,
    /// Creation timestamp.
    #[sqlx(try_from = "crate::time::EpochMillis")]
    pub created_at: Timestamp,
    /// Last update timestamp.
    #[sqlx(try_from = "crate::time::EpochMillis")]
    pub updated_at: Timestamp,
}

impl JobPreset {
    /// Create a new Job Preset.
    pub fn new(
        name: impl Into<String>,
        processor: impl Into<String>,
        config: serde_json::Value,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            description: None,
            category: None,
            processor: processor.into(),
            config: config.to_string(),
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
        }
    }

    /// Create a new Job Preset with description.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Create a new Job Preset with category.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Validate the preset configuration.
    pub fn validate(&self) -> crate::DbResult<()> {
        // Validate processor type
        if !VALID_PROCESSORS.contains(&self.processor.as_str()) {
            return Err(crate::DbError::validation(format!(
                "Invalid processor type '{}'. Valid types: {}",
                self.processor,
                VALID_PROCESSORS.join(", ")
            )));
        }

        // Validate category if provided
        if let Some(ref cat) = self.category
            && !VALID_CATEGORIES.contains(&cat.as_str())
        {
            return Err(crate::DbError::validation(format!(
                "Invalid category '{}'. Valid categories: {}",
                cat,
                VALID_CATEGORIES.join(", ")
            )));
        }

        // Validate config is valid JSON
        if serde_json::from_str::<serde_json::Value>(&self.config).is_err() {
            return Err(crate::DbError::validation("Config must be valid JSON"));
        }

        // Validate name is not empty
        if self.name.trim().is_empty() {
            return Err(crate::DbError::validation("Name cannot be empty"));
        }

        Ok(())
    }
}

/// Pipeline Preset configuration.
///
/// Represents a reusable DAG pipeline configuration that supports
/// fan-in, fan-out, and parallel execution.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct PipelinePreset {
    /// Unique identifier (UUID).
    pub id: String,
    /// Unique name of the preset (e.g., "Standard", "Archive to Cloud").
    pub name: String,
    /// Optional description of what this pipeline does.
    #[sqlx(default)]
    pub description: Option<String>,
    /// DAG pipeline definition (JSON-serialized DagPipelineDefinition).
    /// This is the primary field for defining pipeline structure.
    #[sqlx(default)]
    pub dag_definition: Option<String>,
    /// Pipeline type: 'dag' (default).
    #[sqlx(default)]
    #[serde(default)]
    pub pipeline_type: Option<String>,
    /// Creation timestamp.
    #[sqlx(try_from = "crate::time::EpochMillis")]
    pub created_at: Timestamp,
    /// Last update timestamp.
    #[sqlx(try_from = "crate::time::EpochMillis")]
    pub updated_at: Timestamp,
}

use crate::models::job::DagPipelineDefinition;

impl PipelinePreset {
    /// Create a new DAG Pipeline Preset.
    pub fn new(name: impl Into<String>, dag: DagPipelineDefinition) -> Self {
        let id = uuid::Uuid::new_v4().to_string();
        Self {
            id: id.clone(),
            name: name.into(),
            description: None,
            dag_definition: Some(json::to_string_or_fallback(
                &dag,
                "{}",
                JsonContext::PipelinePresetField {
                    pipeline_preset_id: &id,
                    field: "dag_definition",
                },
                "Failed to serialize dag_definition; storing empty object",
            )),
            pipeline_type: Some("dag".to_string()),
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
        }
    }

    /// Create a new Pipeline Preset with description.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Get the DAG definition if this is a DAG pipeline.
    pub fn get_dag_definition(&self) -> Option<DagPipelineDefinition> {
        let raw = self.dag_definition.as_deref()?;
        json::parse_optional(
            Some(raw),
            JsonContext::PipelinePresetField {
                pipeline_preset_id: &self.id,
                field: "dag_definition",
            },
            "Invalid dag_definition JSON; returning None",
        )
    }

    /// Validate the preset configuration.
    pub fn validate(&self) -> crate::DbResult<()> {
        // Validate name is not empty
        if self.name.trim().is_empty() {
            return Err(crate::DbError::validation("Name cannot be empty"));
        }

        // Validate DAG definition
        if let Some(ref dag_str) = self.dag_definition {
            let dag: DagPipelineDefinition = serde_json::from_str(dag_str).map_err(|e| {
                crate::DbError::validation(format!("Invalid DAG definition: {}", e))
            })?;
            // Validate the DAG structure
            dag.validate()?;
        } else {
            return Err(crate::DbError::validation(
                "Pipeline must have a dag_definition",
            ));
        }

        Ok(())
    }
}

/// Pipeline Recipe configuration.
///
/// Groups up to three stage workflows (`segment`, `paired`, `session`) under an
/// outcome-focused name. Assigning a recipe to a configuration writes a
/// `workflow` step per stage so edits to the recipe's workflows propagate while
/// each stage stays independently overridable.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct PipelineRecipe {
    /// Unique identifier (UUID or deterministic built-in ID).
    pub id: String,
    /// Unique display name (e.g., "Just MP4", "Burn Chat & Back Up to Cloud").
    pub name: String,
    /// Optional plain-language description of the outcome.
    #[sqlx(default)]
    pub description: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 1 (every part).
    #[sqlx(default)]
    pub segment_workflow: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 2 (part + chat ready).
    #[sqlx(default)]
    pub paired_workflow: Option<String>,
    /// Workflow name in `pipeline_presets` for Stage 3 (stream ended).
    #[sqlx(default)]
    pub session_workflow: Option<String>,
    /// Whether this recipe needs Record Danmu enabled to produce its full outcome.
    #[sqlx(default)]
    pub requires_danmu: bool,
    /// Creation timestamp.
    #[sqlx(try_from = "crate::time::EpochMillis")]
    pub created_at: Timestamp,
    /// Last update timestamp.
    #[sqlx(try_from = "crate::time::EpochMillis")]
    pub updated_at: Timestamp,
}

impl PipelineRecipe {
    /// Create a new Pipeline Recipe.
    pub fn new(
        name: impl Into<String>,
        segment_workflow: Option<String>,
        paired_workflow: Option<String>,
        session_workflow: Option<String>,
    ) -> Self {
        let requires_danmu = paired_workflow.is_some();
        let now = crate::time::ms_to_datetime(crate::time::now_ms());
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            description: None,
            segment_workflow,
            paired_workflow,
            session_workflow,
            requires_danmu,
            created_at: now,
            updated_at: now,
        }
    }

    /// Attach a description to this recipe.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Override whether this recipe requires danmu recording.
    pub fn with_requires_danmu(mut self, requires_danmu: bool) -> Self {
        self.requires_danmu = requires_danmu;
        self
    }

    /// All non-empty stage workflow names referenced by this recipe.
    pub fn workflow_names(&self) -> impl Iterator<Item = &str> {
        [
            self.segment_workflow.as_deref(),
            self.paired_workflow.as_deref(),
            self.session_workflow.as_deref(),
        ]
        .into_iter()
        .flatten()
    }

    /// Validate recipe invariants (non-empty name, at least one stage workflow,
    /// and no blank workflow names).
    pub fn validate(&self) -> crate::DbResult<()> {
        if self.name.trim().is_empty() {
            return Err(crate::DbError::validation("Recipe name cannot be empty"));
        }
        for (stage, workflow) in [
            ("segment_workflow", self.segment_workflow.as_deref()),
            ("paired_workflow", self.paired_workflow.as_deref()),
            ("session_workflow", self.session_workflow.as_deref()),
        ] {
            if let Some(name) = workflow
                && name.trim().is_empty()
            {
                return Err(crate::DbError::validation(format!(
                    "{stage} cannot be blank"
                )));
            }
        }
        if self.workflow_names().next().is_none() {
            return Err(crate::DbError::validation(
                "Recipe must link at least one stage workflow",
            ));
        }
        Ok(())
    }
}
