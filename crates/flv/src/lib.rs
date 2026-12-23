//! FLV container framing and audio/video payload inspection.
//!
//! Wire formats follow [Adobe FLV 10.1, Annex E] and [Enhanced RTMP v2]
//! (v2-2026-01-31-r2).
//!
//! The synchronous and asynchronous writers both emit a back-pointer after
//! every tag, including the last tag. Enhanced payloads remain intact when
//! writing, including ModEx and multitrack wrappers.
//!
//! [`FlvTag::classification`] tells what a tag is, and [`FlvTag::packets`] gives
//! what it carries, for each track. The decoder configurations in sequence
//! headers are read by [`FlvTag::video_config`] and [`FlvTag::aac_config`].
//!
//! Parsers cap extended headers at 64 KiB as a resource safeguard. This is an
//! implementation limit, not a restriction imposed by the FLV specification.
//!
//! [Adobe FLV 10.1, Annex E]: https://veovera.github.io/enhanced-rtmp/docs/legacy/video-file-format-v10-1-spec.pdf#page=74
//! [Enhanced RTMP v2]: https://github.com/veovera/enhanced-rtmp/blob/main/docs/enhanced/enhanced-rtmp-v2.md

pub mod audio;
pub mod data;
pub mod encode;
pub mod error;
pub mod framing;
pub mod header;
pub mod packet;
pub mod parser;
pub mod parser_async;
pub mod probe;
pub mod script;
pub mod tag;
pub mod video;
pub mod writer;
pub mod writer_async;

pub use data::FlvData;
pub use error::FlvError;
pub use header::FlvHeader;
pub use media_types::split_reason::{AudioCodecInfo, SplitReason, VideoCodecInfo};
pub use media_types::{Resolution, SampleAspectRatio, VideoGeometry};
pub use packet::{Packet, PacketKind};
pub use probe::probe_video_geometry_from_reader;
pub use tag::{CodecKind, FlvTag, FlvTagType, TagClass};
pub use writer::FlvWriter;
pub use writer_async::FlvEncoder;
