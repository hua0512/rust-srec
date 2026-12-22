mod builder;
pub(crate) mod danmu;
mod danmu_models;
mod metadata;
mod models;
mod mp;
mod sign;
mod tars;
mod web;
mod wup;

pub use builder::Huya;
pub use builder::URL_REGEX;
pub use metadata::metadata_presenter_uid;
pub use sign::{HuyaPlatform, get_anticode};
