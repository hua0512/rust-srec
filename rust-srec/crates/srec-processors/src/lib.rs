//! Pipeline post-processing operators and external upload CLI helpers for `rust-srec`.

pub mod aliyunpan;
pub mod baidupcs;
pub mod clouddrive2;
pub mod hevc_playback;
pub mod openlist;
pub mod processors;
pub(crate) mod tool_support;

pub use processors::*;
pub use srec_core::{CoreError, CoreResult};
