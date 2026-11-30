//! Shared upload command execution, progress parsing, and outcome tracking for
//! `RcloneProcessor`, `RshipProcessor`, `BaiduPcsProcessor`, and
//! `AliyunPanProcessor`.

mod netdisk;
mod rclone;
mod rship;

#[cfg(test)]
pub(super) use netdisk::{
    MARKER_QUEUED, MARKER_REMOTE_PATH, UploadOutcomes, parse_netdisk_upload_outcomes,
};
pub(super) use netdisk::{
    NETDISK_BAR_END, NetdiskCliDialect, UploadCounts, UploadTracker, consume_netdisk_stream,
    detect_aliyunpan_auth_error, run_netdisk_with_logs,
};
pub(super) use rclone::{consume_rclone_stderr, run_rclone_with_progress};
pub(super) use rship::{
    RshipCommandOutput, consume_rship_stderr, consume_rship_stdout, run_rship_with_progress,
};
