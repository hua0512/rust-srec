mod batch_status;
mod builder;
pub mod cookie_utils;
pub mod danmu;
pub mod drm;
mod models;
pub mod qr_login;
pub mod token_refresh;
mod utils;
mod wbi;

pub(crate) use batch_status::BATCH_PROBE;
pub use builder::Bilibili;
pub use builder::BilibiliQuality;
pub use builder::URL_REGEX;
pub use cookie_utils::{
    REFRESH_TOKEN_KEY, embed_refresh_token, extract_cookie_value, extract_refresh_token,
    rebuild_cookies, strip_refresh_token, urls as cookie_urls,
};
pub use danmu::{BilibiliDanmuProtocol, create_bilibili_danmu_provider};
pub use qr_login::{
    QrGenerateResponse, QrLoginError, QrPollResult, QrPollStatus, generate_qr, poll_qr,
};
pub use token_refresh::{RefreshedTokens, TokenRefreshError, refresh_token, validate_token};
pub use utils::{check_response, generate_fake_buvid3, rate_limit_error};
