//! FLV stream processing and fixing library
//!
//! This crate provides tools and components for processing, analyzing, and fixing FLV (Flash Video)
//! streams. It includes functionality for handling common FLV issues like timing inconsistencies,
//! fragmentation, and metadata problems.
//!
//! ## Features
//!
//! - FLV stream analysis and validation
//! - Stream repair: defragmentation, header checks, GOP sorting, duplicate
//!   filtering, timestamp repair, size/duration splitting
//! - Pipeline-based processing architecture with configurable operators
//! - `onMetaData` patching (duration, keyframe index) when an output file closes
//!
//! ## Component Overview
//!
//! - [`FlvPipeline`]: the repair pipeline, configured by [`FlvPipelineConfig`]
//!   (built with [`FlvPipelineConfigBuilder`]); it fixes the operator order
//! - [`LimitOperator`]: the size/duration limit stage on its own, for raw
//!   recordings that skip repair
//! - [`FlvWriter`]: the protocol writer for FLV output, with file rotation and
//!   `onMetaData` patching (duration, keyframe index) when a file closes
//! - [`inject_stats_into_script_data`]: post-hoc patcher for the script tag of
//!   a finished file, using [`FlvAnalyzer`] statistics

mod amf;
mod analyzer;
mod constants;
mod operators;
mod pipeline;
mod script_modifier;
mod utils;
mod writer;
mod writer_task;

#[cfg(test)]
pub mod test_utils;

pub use analyzer::{AnalyzerError, FlvAnalyzer, FlvStats, Keyframe, VideoStats};
pub use operators::{
    ContinuityMode, DuplicateTagFilterConfig, LimitConfig, LimitOperator, ReinjectPolicy,
    RepairStrategy, ScriptFillerConfig, SequenceHeaderChangeMode,
};
pub use pipeline::{FlvPipeline, FlvPipelineConfig, FlvPipelineConfigBuilder};
pub use script_modifier::{ScriptModifierError, inject_stats_into_script_data};
pub use writer::FlvWriter;
pub use writer_task::{FlvStrategyError, FlvWriterConfig};
