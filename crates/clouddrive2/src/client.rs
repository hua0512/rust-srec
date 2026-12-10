use std::fmt;
use std::time::Duration;

use reqwest::header::HeaderValue;

use crate::grpc_web::{Auth, ResponseStream, Transport, deadline_exceeded};
use crate::model::{
    ChannelMessage, HashProgress, ReadAck, ReadData, RemoteEntry, SystemInfo, TokenInfo,
    UploadControl, UploadOperator, UploadTask,
};
use crate::{Error, ServerUrl, proto};

const GET_SYSTEM_INFO: &str = "GetSystemInfo";
const GET_API_TOKEN_INFO: &str = "GetApiTokenInfo";
const GET_SUB_FILES: &str = "GetSubFiles";
const CREATE_FOLDER: &str = "CreateFolder";
const GET_UPLOAD_FILE_LIST: &str = "GetUploadFileList";
const CANCEL_UPLOAD_FILES: &str = "CancelUploadFiles";
const START_REMOTE_UPLOAD: &str = "StartRemoteUpload";
const REMOTE_UPLOAD_CHANNEL: &str = "RemoteUploadChannel";
const REMOTE_READ_DATA: &str = "RemoteReadData";
const REMOTE_HASH_PROGRESS: &str = "RemoteHashProgress";
const REMOTE_UPLOAD_CONTROL: &str = "RemoteUploadControl";

/// Tasks per `GetUploadFileList` page.
const TASK_PAGE_SIZE: u32 = 100;
/// A task list longer than this many pages is reported as an error rather
/// than read forever from a server that ignores the page number.
const MAX_TASK_PAGES: u32 = 100;

/// Time limits for calls. Production values are the [`Default`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// Every call without its own limit below. Default 30 s.
    pub unary: Duration,
    /// A whole [`Client::list_folder`]. A forced refresh of a large folder
    /// makes CloudDrive2 list it on a slow cloud drive first. Default 120 s.
    pub list_folder: Duration,
    /// [`Client::send_read_data`], which carries file data. Default 120 s.
    pub read_data: Duration,
    /// [`Client::start_remote_upload`]. Default 60 s.
    pub start_upload: Duration,
    /// The wait for the response headers of [`Client::open_channel`]; the
    /// channel itself has no time limit. Default 20 s.
    pub channel_headers: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            unary: Duration::from_secs(30),
            list_folder: Duration::from_secs(120),
            read_data: Duration::from_secs(120),
            start_upload: Duration::from_secs(60),
            channel_headers: Duration::from_secs(20),
        }
    }
}

impl Timeouts {
    /// The same limit for every call, such as a short one for a connection
    /// probe.
    pub fn uniform(timeout: Duration) -> Self {
        Self {
            unary: timeout,
            list_folder: timeout,
            read_data: timeout,
            start_upload: timeout,
            channel_headers: timeout,
        }
    }
}

/// A CloudDrive2 server reached with one API token.
///
/// Calls go over the caller's [`reqwest::Client`] as gRPC-Web. That client
/// must not set a total request timeout (`ClientBuilder::timeout`), which
/// would also end the upload channel; this client bounds every call itself
/// ([`Timeouts`]). Cloning is cheap.
#[derive(Clone)]
pub struct Client {
    transport: Transport,
    timeouts: Timeouts,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("server", &self.transport.server.as_str())
            .field(
                "token",
                &self.transport.authorization.as_ref().map(|_| "<redacted>"),
            )
            .field("timeouts", &self.timeouts)
            .finish()
    }
}

impl Client {
    /// A client for `server` that authenticates with `token`, a CloudDrive2
    /// API token. An empty token sends no `authorization` header.
    pub fn new(http: reqwest::Client, server: ServerUrl, token: &str) -> Result<Self, Error> {
        let authorization = if token.is_empty() {
            None
        } else {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| Error::InvalidToken)?;
            value.set_sensitive(true);
            Some(value)
        };
        Ok(Self {
            transport: Transport {
                http,
                server,
                authorization,
            },
            timeouts: Timeouts::default(),
        })
    }

    /// A client whose `authorization` header value is already built.
    #[cfg(any(test, feature = "fake-server"))]
    pub(crate) fn with_authorization(
        http: reqwest::Client,
        server: ServerUrl,
        authorization: HeaderValue,
    ) -> Self {
        Self {
            transport: Transport {
                http,
                server,
                authorization: Some(authorization),
            },
            timeouts: Timeouts::default(),
        }
    }

    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    pub fn server(&self) -> &ServerUrl {
        &self.transport.server
    }

    /// Whether CloudDrive2 is ready and signed in. Sent without the token, so
    /// it answers even when the token is wrong.
    pub async fn system_info(&self) -> Result<SystemInfo, Error> {
        let info: proto::CloudDriveSystemInfo = self
            .transport
            .unary(GET_SYSTEM_INFO, &(), Auth::Public, self.timeouts.unary)
            .await?;
        Ok(info.into())
    }

    /// What the server knows about this client's token: its name, root
    /// directory, expiry and permissions. CloudDrive2 only knows the API
    /// tokens created in its settings, so other values fail.
    pub async fn api_token_info(&self) -> Result<TokenInfo, Error> {
        let token = self
            .transport
            .authorization
            .as_ref()
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or_default();
        let request = proto::StringValue {
            value: token.to_owned(),
        };
        let info: proto::TokenInfo = self
            .transport
            .unary(
                GET_API_TOKEN_INFO,
                &request,
                Auth::Public,
                self.timeouts.unary,
            )
            .await?;
        Ok(info.into())
    }

    /// The entries of the folder at `path` (`/` lists the mounted drives).
    /// `force_refresh` makes CloudDrive2 ask the cloud instead of answering
    /// from its directory cache.
    pub async fn list_folder(
        &self,
        path: &str,
        force_refresh: bool,
    ) -> Result<Vec<RemoteEntry>, Error> {
        let request = proto::ListSubFileRequest {
            path: path.to_owned(),
            force_refresh,
            check_expires: None,
        };
        let timeout = self.timeouts.list_folder;
        let listing = async {
            let mut stream: ResponseStream<proto::SubFilesReply> = self
                .transport
                .server_stream(GET_SUB_FILES, &request, Auth::Token, timeout)
                .await?;
            let mut entries = Vec::new();
            while let Some(reply) = stream.message().await? {
                entries.extend(reply.sub_files.into_iter().map(RemoteEntry::from));
            }
            Ok(entries)
        };
        tokio::time::timeout(timeout, listing)
            .await
            .unwrap_or_else(|_| Err(deadline_exceeded(GET_SUB_FILES, timeout)))
    }

    /// Creates the folder `name` in `parent`. A refusal, including one for a
    /// name that already exists, is [`Error::Rejected`] with the server's
    /// message.
    pub async fn create_folder(&self, parent: &str, name: &str) -> Result<(), Error> {
        let request = proto::CreateFolderRequest {
            parent_path: parent.to_owned(),
            folder_name: name.to_owned(),
        };
        let reply: proto::CreateFolderResult = self
            .transport
            .unary(CREATE_FOLDER, &request, Auth::Token, self.timeouts.unary)
            .await?;
        match reply.result {
            Some(result) if !result.success => Err(Error::Rejected {
                method: CREATE_FOLDER,
                message: result.error_message,
            }),
            _ => Ok(()),
        }
    }

    /// Every remote upload task, read page by page until the list ends.
    ///
    /// The request's text `filter` stays empty: what CloudDrive2 matches it
    /// against is undocumented, so callers pick their tasks by `dest_path`.
    pub async fn upload_tasks(&self) -> Result<Vec<UploadTask>, Error> {
        let mut tasks = Vec::new();
        for page_number in 0..MAX_TASK_PAGES {
            let request = proto::GetUploadFileListRequest {
                // CloudDrive2 does not support `getAll`.
                get_all: false,
                items_per_page: TASK_PAGE_SIZE,
                page_number,
                filter: String::new(),
                status_filter: None,
                operator_type_filter: Some(UploadOperator::RemoteUpload.wire()),
            };
            let reply: proto::GetUploadFileListResult = self
                .transport
                .unary(
                    GET_UPLOAD_FILE_LIST,
                    &request,
                    Auth::Token,
                    self.timeouts.unary,
                )
                .await?;
            let count = reply.upload_files.len();
            tasks.extend(reply.upload_files.into_iter().map(UploadTask::from));
            if count < TASK_PAGE_SIZE as usize {
                return Ok(tasks);
            }
        }
        Err(Error::Rejected {
            method: GET_UPLOAD_FILE_LIST,
            message: format!("the task list did not end within {MAX_TASK_PAGES} pages"),
        })
    }

    /// Cancels the upload tasks with these keys and removes them from the
    /// task list.
    pub async fn cancel_upload_tasks(&self, keys: &[String]) -> Result<(), Error> {
        if keys.is_empty() {
            return Ok(());
        }
        let request = proto::MultpleUploadFileKeyRequest {
            keys: keys.to_vec(),
        };
        self.transport
            .unary(
                CANCEL_UPLOAD_FILES,
                &request,
                Auth::Token,
                self.timeouts.unary,
            )
            .await
    }

    /// Starts uploading a local file of `size` bytes to `path` and returns
    /// the upload id. The server then asks for data and hashes over the
    /// channel; open it first ([`Client::open_channel`]). The client offers
    /// to compute hashes and sends none up front, so a file is only hashed
    /// when the target drive asks for it.
    pub async fn start_remote_upload(&self, path: &str, size: u64) -> Result<String, Error> {
        let request = proto::StartRemoteUploadRequest {
            file_path: path.to_owned(),
            file_size: size,
            known_hashes: Default::default(),
            client_can_calculate_hashes: true,
        };
        let started: proto::RemoteUploadStarted = self
            .transport
            .unary(
                START_REMOTE_UPLOAD,
                &request,
                Auth::Token,
                self.timeouts.start_upload,
            )
            .await?;
        if started.upload_id.is_empty() {
            return Err(Error::Rejected {
                method: START_REMOTE_UPLOAD,
                message: "the server returned no upload id".to_owned(),
            });
        }
        Ok(started.upload_id)
    }

    /// Opens the remote upload channel for `device_id` and returns once the
    /// server has sent its response headers.
    ///
    /// The server keeps one channel per device: opening another with the
    /// same id replaces this one, and the server then repeats the read and
    /// hash requests still unanswered. Keep the device id stable across
    /// restarts.
    pub async fn open_channel(&self, device_id: &str) -> Result<UploadChannel, Error> {
        let request = proto::RemoteUploadChannelRequest {
            device_id: device_id.to_owned(),
        };
        let stream = self
            .transport
            .server_stream(
                REMOTE_UPLOAD_CHANNEL,
                &request,
                Auth::Token,
                self.timeouts.channel_headers,
            )
            .await?;
        Ok(UploadChannel { stream })
    }

    /// Answers a read request with file data.
    pub async fn send_read_data(&self, read: ReadData) -> Result<ReadAck, Error> {
        let request = proto::RemoteReadDataUpload::from(read);
        let reply: proto::RemoteReadDataReply = self
            .transport
            .unary(
                REMOTE_READ_DATA,
                &request,
                Auth::Token,
                self.timeouts.read_data,
            )
            .await?;
        Ok(reply.into())
    }

    /// Reports hashing progress or the final hash of a hash request.
    pub async fn send_hash_progress(&self, progress: HashProgress) -> Result<(), Error> {
        let request = proto::RemoteHashProgressUpload::from(progress);
        let _: proto::RemoteHashProgressReply = self
            .transport
            .unary(
                REMOTE_HASH_PROGRESS,
                &request,
                Auth::Token,
                self.timeouts.unary,
            )
            .await?;
        Ok(())
    }

    /// Cancels, pauses or resumes an upload. The resulting status arrives on
    /// the channel.
    pub async fn control(&self, upload_id: &str, control: UploadControl) -> Result<(), Error> {
        use proto::remote_upload_control_request::Control;
        let control = match control {
            UploadControl::Cancel => Control::Cancel(proto::CancelRemoteUpload {}),
            UploadControl::Pause => Control::Pause(proto::PauseRemoteUpload {}),
            UploadControl::Resume => Control::Resume(proto::ResumeRemoteUpload {}),
        };
        let request = proto::RemoteUploadControlRequest {
            upload_id: upload_id.to_owned(),
            control: Some(control),
        };
        self.transport
            .unary(
                REMOTE_UPLOAD_CONTROL,
                &request,
                Auth::Token,
                self.timeouts.unary,
            )
            .await
    }
}

/// The open remote upload channel: the server's read, hash and status
/// messages for every upload of this device. Dropping it closes the
/// connection.
pub struct UploadChannel {
    stream: ResponseStream<proto::RemoteUploadChannelReply>,
}

impl UploadChannel {
    /// The next message. `Ok(None)` means the server ended the channel with
    /// an `OK` status; a channel that breaks without a status is an error
    /// with [`Code::Unavailable`](crate::Code::Unavailable). After either,
    /// open a new channel.
    ///
    /// Cancel safe: a message is never lost when the future is dropped, so
    /// the call can sit in a `select!` loop.
    pub async fn message(&mut self) -> Result<Option<ChannelMessage>, Error> {
        Ok(self.stream.message().await?.map(ChannelMessage::from))
    }
}

impl fmt::Debug for UploadChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadChannel").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
