//! A client for the CloudDrive2 remote upload protocol.
//!
//! CloudDrive2 mounts cloud drives (115, 123, Quark, PikPak, ...) and serves
//! a gRPC API on its port (19798 by default), also as gRPC-Web. This crate
//! speaks gRPC-Web over HTTP/1.1 with the caller's [`reqwest::Client`], so it
//! works through any proxy that passes ordinary HTTP.
//!
//! A remote upload runs like this: open the device's [`UploadChannel`]
//! ([`Client::open_channel`]), start the upload
//! ([`Client::start_remote_upload`]), then answer the server's
//! [`ChannelRequest`]s for that upload id until a terminal
//! [`UploadStatus`] arrives. Read requests are answered with
//! [`Client::send_read_data`]; hash requests with [`hash_file`] and
//! [`Client::send_hash_progress`].
//!
//! With the `fake-server` feature, the `fake` module provides a scripted
//! CloudDrive2 server for tests.

mod client;
mod error;
mod grpc_web;
mod hash;
mod model;
mod proto;
mod server_url;

#[cfg(any(test, feature = "fake-server"))]
pub mod fake;

pub use client::{Client, Timeouts, UploadChannel};
pub use error::{Code, Error};
pub use hash::{HashAlgorithm, HashOutput, hash_file, pikpak_segment_size};
pub use model::{
    ChannelMessage, ChannelRequest, HashProgress, HashRequest, HashType, ReadAck, ReadData,
    ReadRequest, RemoteEntry, StatusChange, SystemInfo, TokenInfo, TokenPermissions, UploadControl,
    UploadOperator, UploadStatus, UploadTask,
};
pub use server_url::ServerUrl;
