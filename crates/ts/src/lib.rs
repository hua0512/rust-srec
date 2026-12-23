//! Transport Stream (TS) parser for MPEG-2 Transport Stream data
//!
//! This crate provides functionality to parse Program Association Table (PAT),
//! Program Map Table (PMT), PES headers, adaptation fields, descriptors,
//! and SCTE-35 splice information from MPEG-TS (Transport Stream) data.
//!
//! Table and clause numbers of H.222.0 refer to ITU-T H.222.0 V10 (04/2025),
//! which is also published as ISO/IEC 13818-1:2025.

pub mod adaptation_field;
pub mod crc32;
pub mod descriptor;
pub mod error;
pub mod packet;
pub mod parser_zero_copy;
pub mod pat;
pub mod pes;
pub mod pmt;
pub mod probe;
pub mod scte35;

pub use adaptation_field::{AdaptationFieldRef, Pcr};
pub use crc32::{mpeg2_crc32, validate_section_crc32};
pub use descriptor::{Ac3Descriptor, DescriptorIterator, DescriptorRef, LanguageEntry};
pub use error::TsError;
pub use media_types::ColourInfo;
pub use media_types::{Resolution, SampleAspectRatio, VideoGeometry};
pub use packet::{ContinuityMode, ContinuityStatus, PID_CAT, PID_NULL, PID_PAT};
pub use parser_zero_copy::{
    PatProgramIterator, PatProgramRef, PatRef, PmtRef, PmtStreamIterator, PmtStreamRef,
    TsPacketRef, TsParser,
};
pub use pes::PesHeader;
pub use pmt::StreamType;
pub use probe::{StreamingVideoProbe, VideoFormat, probe_video_geometry_from_reader};
pub use scte35::{
    BreakDuration, SpliceCommand, SpliceCommandType, SpliceInfoSection, SpliceInsert, TimeSignal,
};

/// Result type for TS parsing operations
pub type Result<T> = std::result::Result<T, TsError>;
