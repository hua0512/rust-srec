//! Readers and writers for the headers of media streams.
//!
//! [`BitReader`] and [`BitWriter`] handle bit fields, optionally with the
//! emulation prevention of NAL units. [`ByteReader`] handles fields that start
//! on byte boundaries. All of them work on bytes in memory.
//!
//! The parsers of the codec crates share [`Error`], and [`Partial`] for headers
//! that are damaged after the part a caller needs.
#![cfg_attr(all(coverage_nightly, test), feature(coverage_attribute))]
#![deny(missing_docs)]
#![deny(unsafe_code)]

mod bit_reader;
mod bit_writer;
mod byte_reader;
mod error;
mod partial;

pub use bit_reader::BitReader;
pub use bit_writer::BitWriter;
pub use byte_reader::ByteReader;
pub use error::{Error, Result};
pub use partial::Partial;
