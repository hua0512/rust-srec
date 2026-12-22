//! Prices of Bigo gifts. The chat only names the gifts that were sent.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Deserialize;
use tokio::sync::Mutex;
use tracing::debug;

use crate::danmaku::{DanmakuError, Result};
use crate::extractor::default::DEFAULT_UA;

const GIFTS_URL: &str = "https://ta.bigo.tv/official_website/live/giftconfig/getOnlineGifts";

/// The connection to the chat waits for the list, so it has to give up early.
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a list is used. It is the same for every room.
const REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// How soon a failed request is repeated, so that a list which cannot be
/// loaded does not delay every connection.
const RETRY_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Diamonds by gift id.
pub(super) type GiftPrices = HashMap<u64, u64>;

struct Cached {
    prices: Arc<GiftPrices>,
    refresh_at: Instant,
}

static CACHE: Mutex<Option<Cached>> = Mutex::const_new(None);

#[derive(Deserialize)]
struct GiftList {
    data: Vec<Gift>,
}

#[derive(Deserialize)]
struct Gift {
    typeid: u64,
    /// Price in hundredths of a diamond.
    vm_exchange_rate: u64,
}

/// The current prices. Without a list, this is the last one that loaded, or an
/// empty one.
pub(super) async fn load(client: &Client) -> Arc<GiftPrices> {
    let mut cache = CACHE.lock().await;
    let now = Instant::now();
    if let Some(cached) = cache.as_ref()
        && now < cached.refresh_at
    {
        return cached.prices.clone();
    }

    let (prices, valid_for) = match fetch(client).await {
        Ok(prices) => (Arc::new(prices), REFRESH_INTERVAL),
        Err(error) => {
            debug!(%error, "Bigo gift prices are not available");
            let last = cache.take().map(|cached| cached.prices);
            (last.unwrap_or_default(), RETRY_INTERVAL)
        }
    };
    *cache = Some(Cached {
        prices: prices.clone(),
        refresh_at: now + valid_for,
    });
    prices
}

async fn fetch(client: &Client) -> Result<GiftPrices> {
    // The endpoint rejects GET.
    let body = client
        .post(GIFTS_URL)
        .header(reqwest::header::USER_AGENT, DEFAULT_UA)
        .header(reqwest::header::REFERER, "https://www.bigo.tv/")
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| DanmakuError::connection(format!("getOnlineGifts failed: {error}")))?
        .bytes()
        .await
        .map_err(|error| DanmakuError::connection(format!("getOnlineGifts failed: {error}")))?;
    parse(&body)
}

pub(super) fn parse(body: &[u8]) -> Result<GiftPrices> {
    let list: GiftList = serde_json::from_slice(body)
        .map_err(|error| DanmakuError::protocol(format!("getOnlineGifts parse: {error}")))?;
    Ok(list
        .data
        .into_iter()
        .map(|gift| (gift.typeid, gift.vm_exchange_rate / 100))
        .collect())
}
