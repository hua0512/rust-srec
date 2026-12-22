//! Live chat: [`ProviderRegistry`] finds the [`DanmuProvider`] of a stream
//! page, and [`DanmuProvider::connect`] opens a connection to its chat.

mod error;
mod event;
mod gift_value;
mod history;
mod message;
mod provider;
pub(crate) mod proxy;
mod registry;
mod statistics;
pub(crate) mod websocket;
mod writer;

pub use error::{DanmakuError, Result};
pub use event::{DanmuControlEvent, DanmuItem};
pub use gift_value::{Coin, GiftValue};
pub use history::DanmuHistory;
pub use message::{ChatPosition, DanmuMessage, DanmuType};
pub use provider::{ConnectionConfig, DanmuProvider};
pub use proxy::DanmuProxy;
pub use registry::{ProviderRegistry, register_provider};
pub use statistics::{
    AggregatorState, DanmuHighlight, DanmuStatistics, GiftCount, HighlightKind, HighlightPhrase,
    PhraseCount, RateDataPoint, StatisticsAggregator, StatisticsConfig, TopTalker,
};
pub use writer::XmlDanmuWriter;
