//! H.266 (VVC) sequence parameter sets and the `vvcC` configuration record,
//! after ITU-T H.266 (V4, 01/2026) and ISO/IEC 14496-15:2024.
//!
//! [`Sps`] has the elements up to the conformance window. The bit depths and the
//! colours come after all of the coding tool syntax and are not read. MP4 can
//! signal both outside of the SPS. Table numbers in the documentation are those
//! of ITU-T H.266.
//!
//! ```
//! # fn main() -> h266::Result<()> {
//! let sps = h266::Sps::parse(b"\x00\x79\x01\x0c\x00\x0a\x02\x00\xb4\x50")?;
//! assert_eq!(sps.geometry().coded.to_string(), "1280x720");
//! # Ok(())
//! # }
//! ```
//!
//! # Malformed input
//!
//! The parsers take untrusted bytes and return an error rather than panicking.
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
mod profile_tier_level;
mod sps;

pub use bytes_util::{Error, Partial, Result};
pub use h26x::{CropWindow, NalArray, nal_units};

pub use config::{NativePtl, VvcDecoderConfigurationRecord};
pub use nal_unit::{NalUnitHeader, NalUnitType};
pub use profile_tier_level::ProfileTierLevel;
pub use sps::Sps;
