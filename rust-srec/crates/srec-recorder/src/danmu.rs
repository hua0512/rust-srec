//! Danmu (live comment) collection service module.
//!
//! This module provides functionality for collecting live comments (danmu/弹幕)
//! from streaming platforms during live sessions.

mod checkpoint;
pub mod events;
mod lifecycle;
mod outages;
pub mod room;
pub mod runner;
pub mod service;
mod statistics_session;
mod tap;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use events::DanmuEvent;
pub use lifecycle::CollectionSpec;
pub(crate) use lifecycle::CollectionStopReason;
pub use outages::{DanmuOutage, DanmuOutageChange, DanmuOutages};
pub use service::DanmuService;
pub use tap::DanmuTaps;
