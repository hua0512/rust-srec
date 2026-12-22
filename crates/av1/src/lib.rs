//! A crate for decoding and encoding AV1 video headers and OBU bitstreams.
//!
//! Supports:
//! - OBU (Open Bitstream Unit) header parsing and writing
//! - AV1 Codec Configuration Record (ISO BMFF / MPEG-2 TS)
//! - Sequence header OBU parsing
//! - Low-overhead OBU bitstream parsing and writing
//! - ISOBMFF sample payload parsing helpers
//!
//! ## License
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
pub mod error;
mod obu;
pub mod obu_stream;
pub mod sample;

pub use config::{AV1CodecConfigurationRecord, AV1VideoDescriptor};
pub use error::{Av1Error, Result};
pub use obu::utils::{leb128_size, write_leb128};
pub use obu::{ObuExtensionHeader, ObuHeader, ObuType, seq};
