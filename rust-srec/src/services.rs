//! Service layer module.
//!
//! This module provides the service container, startup data upgrades,
//! database maintenance scheduling, and service-level adapters.

pub(crate) mod baidupcs_auth;
pub(crate) mod clouddrive2_connection;
pub(crate) mod config_export;
pub(crate) mod config_import;
pub(crate) mod container;
pub(crate) mod disk;
#[doc(hidden)]
pub mod legacy_upgrade;
#[doc(hidden)]
pub mod maintenance;
pub(crate) mod notification_bridge;
pub(crate) mod openlist_connection;
pub(crate) mod pipeline_ports;

pub use container::{ActiveRecordings, RecordedStreamer, ServiceContainer, ServiceContainerConfig};
