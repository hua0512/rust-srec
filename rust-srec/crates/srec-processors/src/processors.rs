//! Pipeline processors for post-processing tasks.

mod aliyunpan;
mod ass_burnin;
mod audio_extract;
mod baidupcs;
mod clouddrive2;
mod compression;
mod content_check;
mod copy_move;
mod danmaku_factory;
mod delete;
mod execute;
pub(crate) mod hwaccel;
mod inputs;
mod media_driver;
mod merge;
mod metadata;
mod netdisk_driver;
#[cfg(test)]
mod output_tests;
mod outputs;
mod paths;
mod planning;
mod rclone;
mod remux;
mod rship;
mod strm;
#[cfg(test)]
mod test_utils;
mod thumbnail;
mod traits;
mod upload_fs;
mod upload_runner;
pub mod utils;

pub use self::clouddrive2::{CloudDrive2Config, CloudDrive2Processor};
pub use aliyunpan::{AliyunPanConfig, AliyunPanDrive, AliyunPanPolicy, AliyunPanProcessor};
pub use ass_burnin::{AssBurnInConfig, AssBurnInProcessor, AssMatchStrategy};
pub use audio_extract::AudioExtractProcessor;
pub use baidupcs::{BaiduPcsConfig, BaiduPcsPolicy, BaiduPcsProcessor};
pub use compression::{
    CompressionProcessor, ZipArchiveEntry, ZipArchiveError, write_streaming_zip,
};
pub use copy_move::{CopyMoveConfig, CopyMoveOperation, CopyMoveProcessor};
pub use danmaku_factory::{DanmakuFactoryConfig, DanmakuFactoryProcessor, DanmakuResolutionMode};
pub use delete::DeleteProcessor;
pub use execute::ExecuteCommandProcessor;
pub use hwaccel::probe::{
    FfmpegCapabilities, probe_ffmpeg_capabilities, probe_host_ffmpeg_capabilities,
};
pub use merge::{MergeConfig, MergeProcessor};
pub use metadata::{METADATA_EXTENSIONS, MetadataProcessor};
pub use rclone::RcloneProcessor;
pub use remux::RemuxProcessor;
pub use rship::{RshipConfig, RshipOperation, RshipProcessor};
pub use strm::{StrmConfig, StrmProcessor};
pub use thumbnail::ThumbnailProcessor;
pub use traits::{
    ConfigProblem, ConfirmedUpload, JobLogSink, LocalFileFingerprint, Processor, ProcessorContext,
    ProcessorInput, ProcessorOutput, ProcessorType, UploadItemStatus, UploadResultItem,
};
