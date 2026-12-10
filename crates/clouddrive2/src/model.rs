//! Typed values of the calls this crate makes, and their wire conversions.

use bytes::Bytes;

use crate::proto;
use crate::proto::remote_upload_channel_reply::Request as WireRequest;

/// The server state from `GetSystemInfo`, which needs no token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemInfo {
    /// CloudDrive2 is signed in to its own account.
    pub is_login: bool,
    /// The signed-in account, masked by the server (`abcd***.com`).
    pub user_name: String,
    pub system_ready: bool,
    pub system_message: Option<String>,
    pub has_error: bool,
}

/// What the server knows about the client's API token, from
/// `GetApiTokenInfo`. Never carries the token itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub friendly_name: String,
    /// The directory the token is confined to; empty or `/` for none.
    pub root_dir: String,
    /// Seconds until the token expires; `None` when it never does.
    pub expires_in: Option<u64>,
    /// `None` when the server sent no permission set.
    pub permissions: Option<TokenPermissions>,
}

/// The token permissions that bear on remote uploads. The server's
/// permission set has more flags; these are the ones this crate's calls
/// plausibly need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenPermissions {
    pub allow_list: bool,
    pub allow_create_folder: bool,
    pub allow_write: bool,
    pub allow_get_transfer_tasks: bool,
    pub allow_modify_transfer_tasks: bool,
    pub allow_push_message: bool,
}

/// A file or folder in a folder listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub id: String,
    pub name: String,
    /// The absolute path in CloudDrive2, such as `/115/Recordings/a.flv`.
    pub full_path: String,
    pub size: u64,
    pub is_directory: bool,
    /// The drive that holds the entry accepts no writes.
    pub read_only: bool,
}

/// An entry of CloudDrive2's upload task list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadTask {
    /// The key `CancelUploadFiles` takes.
    pub key: String,
    pub dest_path: String,
    pub size: u64,
    pub transferred_bytes: u64,
    pub status: UploadStatus,
    pub error_message: String,
    pub operator: UploadOperator,
}

/// The state of an upload, from the task list or a channel status message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UploadStatus {
    WaitforPreprocessing,
    Preprocessing,
    Cancelled,
    Transfer,
    Pause,
    Finish,
    Skipped,
    Inqueue,
    Ignored,
    Error,
    FatalError,
    /// A value this client does not know.
    Other(i32),
}

impl UploadStatus {
    pub fn from_wire(value: i32) -> Self {
        use proto::upload_file_info::Status;
        match Status::try_from(value) {
            Ok(Status::WaitforPreprocessing) => Self::WaitforPreprocessing,
            Ok(Status::Preprocessing) => Self::Preprocessing,
            Ok(Status::Cancelled) => Self::Cancelled,
            Ok(Status::Transfer) => Self::Transfer,
            Ok(Status::Pause) => Self::Pause,
            Ok(Status::Finish) => Self::Finish,
            Ok(Status::Skipped) => Self::Skipped,
            Ok(Status::Inqueue) => Self::Inqueue,
            Ok(Status::Ignored) => Self::Ignored,
            Ok(Status::Error) => Self::Error,
            Ok(Status::FatalError) => Self::FatalError,
            Err(_) => Self::Other(value),
        }
    }

    pub fn wire(self) -> i32 {
        use proto::upload_file_info::Status;
        match self {
            Self::WaitforPreprocessing => Status::WaitforPreprocessing as i32,
            Self::Preprocessing => Status::Preprocessing as i32,
            Self::Cancelled => Status::Cancelled as i32,
            Self::Transfer => Status::Transfer as i32,
            Self::Pause => Status::Pause as i32,
            Self::Finish => Status::Finish as i32,
            Self::Skipped => Status::Skipped as i32,
            Self::Inqueue => Status::Inqueue as i32,
            Self::Ignored => Status::Ignored as i32,
            Self::Error => Status::Error as i32,
            Self::FatalError => Status::FatalError as i32,
            Self::Other(value) => value,
        }
    }

    /// The upload has ended: `Finish`, `Skipped`, `Cancelled`, `Ignored`,
    /// `Error` or `FatalError`.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Finish
                | Self::Skipped
                | Self::Cancelled
                | Self::Ignored
                | Self::Error
                | Self::FatalError
        )
    }
}

/// What started an upload task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UploadOperator {
    Mount,
    Copy,
    BackupFile,
    RemoteUpload,
    Other(i32),
}

impl UploadOperator {
    pub fn from_wire(value: i32) -> Self {
        use proto::upload_file_info::OperatorType;
        match OperatorType::try_from(value) {
            Ok(OperatorType::Mount) => Self::Mount,
            Ok(OperatorType::Copy) => Self::Copy,
            Ok(OperatorType::BackupFile) => Self::BackupFile,
            Ok(OperatorType::RemoteUpload) => Self::RemoteUpload,
            Err(_) => Self::Other(value),
        }
    }

    pub fn wire(self) -> i32 {
        use proto::upload_file_info::OperatorType;
        match self {
            Self::Mount => OperatorType::Mount as i32,
            Self::Copy => OperatorType::Copy as i32,
            Self::BackupFile => OperatorType::BackupFile as i32,
            Self::RemoteUpload => OperatorType::RemoteUpload as i32,
            Self::Other(value) => value,
        }
    }
}

/// A hash algorithm as numbered by CloudDrive2 (`CloudDriveFile.HashType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HashType {
    Md5,
    Sha1,
    PikPakSha1,
    /// A type this client cannot compute, including `0` (unknown).
    Other(u32),
}

impl HashType {
    pub fn from_wire(value: u32) -> Self {
        match value {
            1 => Self::Md5,
            2 => Self::Sha1,
            3 => Self::PikPakSha1,
            other => Self::Other(other),
        }
    }

    pub fn wire(self) -> u32 {
        match self {
            Self::Md5 => 1,
            Self::Sha1 => 2,
            Self::PikPakSha1 => 3,
            Self::Other(value) => value,
        }
    }
}

/// One message of the remote upload channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelMessage {
    pub upload_id: String,
    pub request: ChannelRequest,
}

/// What the server asks for, or reports, about one upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelRequest {
    /// Send the bytes `[offset, offset + length)` with
    /// [`Client::send_read_data`](crate::Client::send_read_data).
    Read(ReadRequest),
    /// Hash the file and report with
    /// [`Client::send_hash_progress`](crate::Client::send_hash_progress).
    Hash(HashRequest),
    /// The upload's status changed.
    Status(StatusChange),
    /// A message without a request this client knows.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadRequest {
    pub offset: u64,
    pub length: u64,
    pub lazy_read: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HashRequest {
    pub hash_type: HashType,
    /// For MD5: also return the MD5 of each block of this many bytes. A
    /// block size of `0` on the wire means no blocks and is `None` here.
    pub block_size: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusChange {
    pub status: UploadStatus,
    pub error_message: String,
}

/// File data answering a [`ReadRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadData {
    pub upload_id: String,
    pub offset: u64,
    /// The bytes from `offset`; their length is sent as the reply's length.
    pub data: Bytes,
    /// Echoes the request's `lazy_read`.
    pub lazy_read: bool,
    /// These bytes reach the end of the file.
    pub is_last_chunk: bool,
}

/// The server's acknowledgement of [`ReadData`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadAck {
    pub success: bool,
    pub error_message: String,
    pub bytes_received: u64,
    pub is_last_chunk: bool,
}

/// Hashing progress for a [`HashRequest`]. The final message of a request
/// carries `hash_value` (and `block_hashes` for MD5 with a block size); a
/// final message without a value ends a request that will not be answered,
/// such as a cancelled one or an unknown hash type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HashProgress {
    pub upload_id: String,
    pub hash_type: HashType,
    pub bytes_hashed: u64,
    pub total_bytes: u64,
    pub hash_value: Option<String>,
    pub block_hashes: Vec<String>,
}

/// A command for `RemoteUploadControl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadControl {
    Cancel,
    Pause,
    Resume,
}

impl From<proto::CloudDriveSystemInfo> for SystemInfo {
    fn from(info: proto::CloudDriveSystemInfo) -> Self {
        Self {
            is_login: info.is_login,
            user_name: info.user_name,
            system_ready: info.system_ready,
            system_message: info.system_message,
            has_error: info.has_error.unwrap_or(false),
        }
    }
}

impl From<proto::TokenInfo> for TokenInfo {
    fn from(info: proto::TokenInfo) -> Self {
        Self {
            friendly_name: info.friendly_name,
            root_dir: info.root_dir,
            expires_in: info.expires_in.filter(|&seconds| seconds > 0),
            permissions: info.permissions.map(|permissions| TokenPermissions {
                allow_list: permissions.allow_list,
                allow_create_folder: permissions.allow_create_folder,
                allow_write: permissions.allow_write,
                allow_get_transfer_tasks: permissions.allow_get_transfer_tasks,
                allow_modify_transfer_tasks: permissions.allow_modify_transfer_tasks,
                allow_push_message: permissions.allow_push_message,
            }),
        }
    }
}

impl From<proto::CloudDriveFile> for RemoteEntry {
    fn from(file: proto::CloudDriveFile) -> Self {
        Self {
            id: file.id,
            name: file.name,
            full_path: file.full_path_name,
            size: u64::try_from(file.size).unwrap_or(0),
            // `isDirectory` is what CloudDrive2's own clients read. `fileType`
            // cannot stand alone: its default, 0, means a directory.
            is_directory: file.is_directory,
            read_only: file.read_only,
        }
    }
}

impl From<proto::UploadFileInfo> for UploadTask {
    fn from(info: proto::UploadFileInfo) -> Self {
        Self {
            key: info.key,
            dest_path: info.dest_path,
            size: info.size,
            transferred_bytes: info.transfered_bytes,
            status: UploadStatus::from_wire(info.status_enum),
            error_message: info.error_message,
            operator: UploadOperator::from_wire(info.operator_type),
        }
    }
}

impl From<proto::RemoteUploadChannelReply> for ChannelMessage {
    fn from(reply: proto::RemoteUploadChannelReply) -> Self {
        let request = match reply.request {
            Some(WireRequest::ReadData(read)) => ChannelRequest::Read(ReadRequest {
                offset: read.offset,
                length: read.length,
                lazy_read: read.lazy_read,
            }),
            Some(WireRequest::HashData(hash)) => ChannelRequest::Hash(HashRequest {
                hash_type: HashType::from_wire(hash.hash_type),
                block_size: hash.block_size.filter(|&size| size > 0),
            }),
            Some(WireRequest::StatusChanged(status)) => ChannelRequest::Status(StatusChange {
                status: UploadStatus::from_wire(status.status),
                error_message: status.error_message,
            }),
            None => ChannelRequest::Unknown,
        };
        Self {
            upload_id: reply.upload_id,
            request,
        }
    }
}

impl From<proto::RemoteReadDataReply> for ReadAck {
    fn from(reply: proto::RemoteReadDataReply) -> Self {
        Self {
            success: reply.success,
            error_message: reply.error_message,
            bytes_received: reply.bytes_received,
            is_last_chunk: reply.is_last_chunk,
        }
    }
}

impl From<ReadData> for proto::RemoteReadDataUpload {
    fn from(read: ReadData) -> Self {
        Self {
            upload_id: read.upload_id,
            offset: read.offset,
            length: read.data.len() as u64,
            lazy_read: read.lazy_read,
            data: read.data,
            is_last_chunk: read.is_last_chunk,
        }
    }
}

impl From<HashProgress> for proto::RemoteHashProgressUpload {
    fn from(progress: HashProgress) -> Self {
        Self {
            upload_id: progress.upload_id,
            bytes_hashed: progress.bytes_hashed,
            total_bytes: progress.total_bytes,
            // The wire enum is an int32; a type beyond its range cannot be
            // echoed and is reported as unknown.
            hash_type: i32::try_from(progress.hash_type.wire()).unwrap_or(0),
            hash_value: progress.hash_value,
            block_hashes: progress.block_hashes,
        }
    }
}
