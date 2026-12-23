//! Live chat: [`ProviderRegistry::resolve`] finds the [`DanmuRoom`] of a stream
//! page, and [`DanmuRoom::connect`] opens a connection to it.

mod error;
mod event;
mod gift_value;
mod history;
mod message;
mod provider;
pub(crate) mod proxy;
mod registry;
mod room;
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
pub use room::DanmuRoom;
pub use statistics::{
    AggregatorState, DanmuHighlight, DanmuStatistics, GiftCount, HighlightKind, HighlightPhrase,
    PhraseCount, RateDataPoint, StatisticsAggregator, StatisticsConfig, TopTalker,
};
pub use writer::XmlDanmuWriter;
