//! What a decoder configuration record says about its stream, whichever video
//! codec it is for.
//!
//! [`VideoConfig::parse`] picks the parser for a codec and keeps what all of
//! them have in common. The crates of the codecs have the rest:
//!
//! | Crate | Codec specification | Configuration record |
//! | --- | --- | --- |
//! | [`h264`] | ITU-T H.264 (V16, 06/2026) | `avcC`, ISO/IEC 14496-15:2024 |
//! | [`h265`] | ITU-T H.265 (V11, 01/2026) | `hvcC`, ISO/IEC 14496-15:2024 |
//! | [`h266`] | ITU-T H.266 (V4, 01/2026) | `vvcC`, ISO/IEC 14496-15:2024 |
//! | [`av1`] | AV1 1.0.0 with Errata 1 | `av1C`, AV1-ISOBMFF 1.3.0 |
//!
//! ```
//! use codecs::{VideoCodec, VideoConfig};
//!
//! # fn main() -> codecs::Result<()> {
//! let record = b"\x81\x0d\x0c\x00\x0a\x0f\x00\x00\x00\x6a\xef\xbf\xe1\xbc\x02\x19\x90\x10\x10\
//!     \x10\x40";
//! let config = VideoConfig::parse(VideoCodec::Av1, record)?;
//! assert_eq!(config.level, Some(13));
//! assert_eq!(config.geometry.unwrap().coded.to_string(), "3840x2160");
//! # Ok(())
//! # }
//! ```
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

mod video_config;

pub use bytes_util::{Error, Result};

pub use video_config::{VideoCodec, VideoConfig};
