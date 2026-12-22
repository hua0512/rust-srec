pub(crate) mod abogus;
pub(crate) mod apis;
mod builder;
pub(crate) mod danmu;
mod metadata;
pub(crate) mod models;
mod request;
pub(crate) mod sign;
mod signature;
mod streams;
pub(crate) mod utils;

pub use builder::URL_REGEX;
pub use builder::{Douyin, DouyinExtractorConfig};
pub use signature::generate_xbogus;

// Generated from `proto/douyin.proto` by `generated_protos_are_current` in
// the parent module.
#[rustfmt::skip]
#[expect(dead_code, reason = "the schema has empty messages that only group others")]
mod douyin_proto;
