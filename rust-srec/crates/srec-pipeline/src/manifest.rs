//! Per-segment pairing of the video and danmu inputs handed to a paired-segment
//! or session-complete pipeline.
//!
//! Canonical types live in [`srec_core::domain::processor`].

pub use srec_core::domain::processor::{
    FailedSegment, ManifestScope, ManifestSegment, PipelineInputManifest,
};
