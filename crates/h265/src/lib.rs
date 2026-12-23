//! H.265 (HEVC) sequence parameter sets and the `hvcC` configuration record,
//! after ITU-T H.265 (V11, 01/2026) and ISO/IEC 14496-15:2024.
//!
//! [`Sps`] has every element of the SPS and its extensions. Table and equation
//! numbers in the documentation are those of ITU-T H.265.
//!
//! ```
//! # fn main() -> h265::Result<()> {
//! let sps = b"\x42\x01\x01\x01\x40\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x78\xa0\
//!     \x03\xc0\x80\x11\x07\xcb\x96\xb4\xa4\x25\x92\xe3\x01\x6a\x02\x02\x02\x08\x00\x00\x03\x00\
//!     \x08\x00\x00\x03\x00\xf3\x00\x2e\xf2\x88\x00\x02\x62\x5a\x00\x00\x13\x12\xd0\x20";
//! let sps = h265::Sps::parse(sps)?;
//! assert_eq!(sps.geometry().coded.to_string(), "1920x1080");
//! assert_eq!(sps.profile_tier_level.level_idc, 120);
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
//!
//! # Credits
//!
//! This crate started as a fork of
//! [scuffle_h265](https://crates.io/crates/scuffle_h265), by
//! [Scuffle](https://github.com/ScuffleCloud/scuffle).
//!
//! # License
//!
//! This project is licensed under the [MIT](https://github.com/hua0512/rust-srec/blob/main/LICENSE-MIT) or
//! [Apache-2.0](https://github.com/hua0512/rust-srec/blob/main/LICENSE-APACHE) license. You can choose between one of
//! them if you use this work.
//!
//! `SPDX-License-Identifier: MIT OR Apache-2.0`
#![cfg_attr(all(coverage_nightly, test), feature(coverage_attribute))]
#![deny(missing_docs)]
#![deny(unsafe_code)]

mod config;
mod nal_unit;
mod sps;

pub use bytes_util::{Error, Partial, Result};
pub use h26x::{
    AspectRatio, ChromaLocation, ColourDescription, CropWindow, DisplayInfo, NalArray, VideoFormat,
    VideoSignal, nal_units,
};

pub use config::HevcDecoderConfigurationRecord;
pub use nal_unit::{NalUnitHeader, NalUnitType};
pub use sps::{
    BitstreamRestriction, CpbParameters, HrdParameters, HrdSubLayer, LongTermRefPic, Palette, Pcm,
    ProfileTierLevel, RangeConstraints, RefPic, ScalingListData, ShortTermRefPicSet, Sps,
    Sps3dExtension, SpsMultilayerExtension, SpsRangeExtension, SpsSccExtension, SubLayerOrdering,
    SubPicCpbParameters, SubPicHrdParameters, TimingInfo, VuiParameters,
};
