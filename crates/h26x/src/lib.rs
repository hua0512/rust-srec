//! What H.264, H.265 and H.266 have in common: the byte stream format, how
//! configuration records store NAL units, picture cropping and the start of the
//! video usability information.
//!
//! The crate of each codec builds on this one and exports the types that appear
//! in its own API.
#![cfg_attr(all(coverage_nightly, test), feature(coverage_attribute))]
#![deny(missing_docs)]
#![deny(unsafe_code)]

mod annex_b;
mod display_info;
mod nal_array;
mod window;

pub use bytes_util::{Error, Partial, Result};

pub use annex_b::nal_units;
pub use display_info::{
    AspectRatio, ChromaLocation, ColourDescription, DisplayInfo, VideoFormat, VideoSignal,
};
pub use nal_array::{NalArray, check_record_version, read_nal_unit, write_nal_unit};
pub use window::{CropWindow, chroma_subsampling};

/// Bits per second of a coded picture buffer, from `bit_rate_value_minus1` and
/// `bit_rate_scale` (H.264 equation E-81, H.265 equation E-87).
pub const fn hrd_bit_rate(value_minus1: u32, scale: u8) -> u64 {
    (value_minus1 as u64 + 1) << (6 + (scale & 0xf))
}

/// Bits in a coded picture buffer, from `cpb_size_value_minus1` and
/// `cpb_size_scale` (H.264 equation E-82, H.265 equation E-88).
pub const fn hrd_cpb_size(value_minus1: u32, scale: u8) -> u64 {
    (value_minus1 as u64 + 1) << (4 + (scale & 0xf))
}
