mod box_utils;
pub mod cenc;
mod fourcc;
pub mod fragment;
pub mod independent;
pub mod isobmff;
pub mod merge;
mod moof;
pub mod probe;
pub mod sidx;
#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;
pub mod timing;

pub use codecs::VideoCodec;
pub use fourcc::FourCc;
pub use media_types::ColourInfo;
pub use media_types::{Resolution, Rotation, SampleAspectRatio, VideoGeometry};
pub use probe::{
    probe_video_geometry, probe_video_geometry_from_bytes, probe_video_geometry_from_reader,
};
