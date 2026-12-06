//! # Pipeline Common
//!
//! This crate provides common abstractions for building media processing pipelines.
//! It defines generic traits and implementations that can be used across different
//! types of media processors, including FLV and HLS streams.
//!
//! ## Features
//!
//! - Generic `Processor<T>` trait for processing any type of data
//! - Generic `Pipeline<T>` implementation for chaining processors
//! - Threaded pipelines (`channel_pipeline`) and a generic writer task with
//!   file rotation
//! - Manual split control, progress reporting and `StreamerContext`
//!   (cancellation and shared state)
//!
//! ## License
//!
//! MIT OR Apache-2.0
//!
//! ## Authors
//!
//! - hua0512
//!

use std::path::Path;
use std::sync::Arc;

use thiserror::Error;

mod cancellation;
mod channel_pipeline;
mod config;
mod context;
mod crc32;
mod manual_split;
mod pipeline;
mod processor;
mod run_completion;
mod split_reason;
mod utils;
mod writer_task;

/// Re-export key traits and types
pub use channel_pipeline::{
    ChannelSpec, PipelineReceiver, PipelineSender, SpawnedPipeline, passthrough_channel,
    spawn_pipeline,
};
pub use context::StreamerContext;
pub use crc32::{crc32, crc32_update};
pub use manual_split::{
    ManualSplitControl, ManualSplitError, ManualSplitExpiryReason, ManualSplitSnapshot,
    ManualSplitStatus, ManualSplitUpdates,
};
pub use pipeline::{Pipeline, ProgressSink, ProgressThrottle};
pub use processor::Processor;
pub use run_completion::{RunCompletionError, settle_run};
pub use utils::{
    expand_filename_template, expand_path_template, expand_path_template_at, sanitize_filename,
};

pub use writer_task::{
    FormatStrategy, PostWriteAction, ProgressCallback, ProgressConfig, SegmentCompleted,
    SplitTemplateResolver, WriterConfig, WriterError, WriterProgress, WriterState, WriterStats,
    WriterTask,
};

pub use split_reason::{
    AudioCodecInfo, DiscontinuityChange, DiscontinuityDetails, SplitReason, VideoCodecInfo,
};

pub use cancellation::CancellationToken;
pub use config::{PipelineConfig, PipelineConfigBuilder};

/// Common error type for pipeline operations
#[derive(Error, Debug)]
pub enum PipelineError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Operation was cancelled")]
    Cancelled,

    #[error("Channel closed: {0}")]
    ChannelClosed(&'static str),

    #[error("{0}")]
    Strategy(#[source] Box<dyn std::error::Error + Send + Sync>),

    #[error("Upstream error: {0}")]
    Upstream(#[source] Box<dyn std::error::Error + Send + Sync>),

    #[error("Stage process failed ({stage}): {source}")]
    StageProcess {
        stage: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    #[error("Stage finish failed ({stage}): {source}")]
    StageFinish {
        stage: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

pub trait ProtocolWriter: Send + 'static {
    type Item: Send + 'static;

    fn get_state(&self) -> &WriterState;

    fn run(&mut self, input: PipelineReceiver<Self::Item>) -> Result<WriterStats, WriterError>;
}

/// A writer that reports the files it opens and closes, and its progress.
pub trait WriterCallbacks {
    /// Called when a file is opened, with its path and sequence number.
    fn set_on_segment_start_callback<F>(&mut self, callback: F)
    where
        F: Fn(&Path, u32) + Send + Sync + 'static;

    /// Called when a file is closed.
    fn set_on_segment_complete_callback<F>(&mut self, callback: F)
    where
        F: Fn(SegmentCompleted<'_>) + Send + Sync + 'static;

    /// Called with the writer's progress, at the default intervals.
    fn set_progress_callback<F>(&mut self, callback: F)
    where
        F: Fn(WriterProgress) + Send + Sync + 'static;

    /// Called with the writer's progress, at custom intervals.
    fn set_progress_callback_with_config<F>(&mut self, callback: F, config: ProgressConfig)
    where
        F: Fn(WriterProgress) + Send + Sync + 'static;

    /// Resolves an updated filename template for files opened after a split.
    fn set_split_template_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&SplitReason) -> Option<String> + Send + Sync + 'static;
}

pub trait PipelineProvider: Send + 'static {
    type Item: Send + 'static;
    type Config: Send + 'static;

    fn with_config(
        context: Arc<StreamerContext>,
        common_config: &PipelineConfig,
        config: Self::Config,
    ) -> Self;

    fn build_pipeline(&self) -> Pipeline<Self::Item>;
}
