//! Danmu (live comment) collection service module.
//!
//! This module provides functionality for collecting live comments (danmu/弹幕)
//! from streaming platforms during live sessions.
//!
//! Core types are re-exported from `platforms_parser::danmaku` for reusability.

// Re-export core types from platforms-parser
pub use platforms_parser::danmaku::{
    AggregatorState, DanmuConnection, DanmuControlEvent, DanmuHighlight, DanmuItem, DanmuMessage,
    DanmuProvider, DanmuStatistics, DanmuType, HighlightKind, HighlightPhrase, HuyaDanmuProvider,
    PhraseCount, ProviderRegistry, RateDataPoint, StatisticsAggregator, StatisticsConfig,
    TopTalker, TwitchDanmuProvider, XmlDanmuWriter, escape_xml, message_type_to_int,
};

// Local modules (application-specific)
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
