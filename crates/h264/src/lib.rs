//! H.264 (AVC) sequence parameter sets and the `avcC` configuration record,
//! after ITU-T H.264 (V16, 06/2026) and ISO/IEC 14496-15:2024.
//!
//! [`Sps`] and [`AvcDecoderConfigurationRecord`] have every element of their
//! syntax and can be written back. Table and equation numbers in the
//! documentation are those of ITU-T H.264.
//!
//! ```
//! use h264::{AvcDecoderConfigurationRecord, Sps};
//!
//! # fn main() -> h264::Result<()> {
//! let sps = b"\x67\x64\x00\x1f\xac\xd9\x41\xe0\x6d\xf9\xe6\xa0\x20\x20\x28\x00\
//!     \x00\x03\x00\x08\x00\x00\x03\x01\xe0\x78\xc1\x8c\xb0";
//! let pps = b"\x68\xeb\xe3\xcb\x22\xc0";
//!
//! let parsed = Sps::parse(sps)?;
//! assert_eq!(parsed.geometry().coded.to_string(), "480x852");
//! assert_eq!(parsed.frame_rate(), Some(30.0));
//!
//! let mut record = Vec::new();
//! AvcDecoderConfigurationRecord::from_parameter_sets(sps, pps)?.write(&mut record)?;
//! assert_eq!(AvcDecoderConfigurationRecord::parse(&record)?.sps, [sps]);
//! # Ok(())
//! # }
//! ```
//!
//! # Malformed input
//!
//! The parsers take untrusted bytes and return an error rather than panicking.
//! Values are checked where a wrong one shows that the rest is not readable,
//! and are otherwise returned as they are. `parse_partial` keeps what comes
//! before an error, which is enough for the picture size of a damaged SPS.
#![cfg_attr(all(coverage_nightly, test), feature(coverage_attribute))]
#![deny(missing_docs)]
#![deny(unsafe_code)]

mod config;
mod nal_unit_type;
mod sps;

pub use bytes_util::{Error, Partial, Result};
pub use h26x::{
    AspectRatio, ChromaLocation, ColourDescription, CropWindow, DisplayInfo, VideoFormat,
    VideoSignal, nal_units,
};

pub use config::{AvcDecoderConfigurationRecord, AvcHighProfileFields};
pub use nal_unit_type::NalUnitType;
pub use sps::{
    BitstreamRestriction, ChromaFormat, CpbParameters, HrdParameters, PicOrderCnt,
    PicOrderCntType1, Sps, TimingInfo, VuiParameters,
};
