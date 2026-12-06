//! HLS stream processing library
//!
//! This crate provides tools and components for processing and analyzing HLS (HTTP Live Streaming)
//! streams.
//!
//! ## Features
//!
//! - Pipeline-based processing architecture
//! - Configurable processing operators
//! - TS and fMP4 output writing
//!
//! ## Component Overview
//!
//! - [`HlsPipeline`]: defragmentation, segment splitting and segment limits,
//!   configured by [`HlsPipelineConfig`]
//! - [`DefragmentOperator`], [`SegmentSplitOperator`]: pipeline stages that
//!   can also run on their own
//! - [`HlsWriter`]: TS/fMP4 writer task with file rotation

mod analyzer;
mod operators;
mod output_state;
mod pipeline;
mod writer_task;

#[cfg(test)]
mod test_support;

pub use operators::{DefragmentOperator, SegmentSplitOperator};
pub use pipeline::{HlsPipeline, HlsPipelineConfig};
pub use writer_task::{HlsWriter, HlsWriterConfig};
