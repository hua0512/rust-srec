//! AV1 open bitstream units, sequence headers and the `av1C` configuration
//! record, after the AV1 specification 1.0.0 with Errata 1 and AV1-ISOBMFF
//! 1.3.0.
//!
//! [`SequenceHeader`] has every element of the sequence header. Section numbers
//! in the documentation are those of the AV1 specification.
//!
//! ```
//! # fn main() -> av1::Result<()> {
//! let sample = b"\x0a\x0f\x00\x00\x00\x6a\xef\xbf\xe1\xbc\x02\x19\x90\x10\x10\x10\x40";
//! for obu in av1::obus(sample) {
//!     let obu = obu?;
//!     assert_eq!(obu.obu_type, av1::ObuType::SEQUENCE_HEADER);
//!     let header = av1::SequenceHeader::parse(obu.payload)?;
//!     assert_eq!(header.geometry().coded.to_string(), "3840x2160");
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Malformed input
//!
//! The parsers take untrusted bytes and return an error rather than panicking.
//! Reserved bits are ignored, as decoders have to do.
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
mod obu;
mod sequence_header;

pub use bytes_util::{Error, Partial, Result};

pub use config::Av1CodecConfigurationRecord;
pub use obu::{Obu, ObuExtension, ObuType, leb128_size, obus, write_leb128};
pub use sequence_header::{
    ColorConfig, DecoderModelInfo, FrameIds, OperatingParametersInfo, OperatingPoint,
    SequenceHeader, TimingInfo,
};
