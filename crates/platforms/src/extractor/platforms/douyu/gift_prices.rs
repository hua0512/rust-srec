//! Prices of Douyu gifts. The chat only names the gifts that were sent.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::Client;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use tracing::debug;

use crate::danmaku::{DanmakuError, Result};
use crate::extractor::default::DEFAULT_UA;

/// Also knows the gifts that a room's gift list leaves out.
const GIFT_URL: &str = "https://gift.douyucdn.cn/api/gift/v5/web/single";

/// The chat waits for a price, so a request has to give up early.
const FETCH_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a price is used.
const REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// How long to go without requests after a failed one, so that an unreachable
/// server does not hold up the chat for every gift.
const RETRY_INTERVAL: Duration = Duration::from_secs(60);

/// Prices looked up so far. Clones share them: a gift costs the same in every
/// room.
#[derive(Clone, Default)]
pub(super) struct GiftPrices(Arc<Mutex<Lookups>>);

#[derive(Default)]
struct Lookups {
    known: FxHashMap<u64, Known>,
    paused_until: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Known {
    price: Option<u64>,
    refresh_at: Instant,
}

impl GiftPrices {
    /// The price of a gift in hundredths of a fin, or `None` if it is not sold
    /// for fins or its price is not available.
    pub(super) async fn price(&self, client: &Client, gift_id: u64) -> Option<u64> {
        let last_price = {
            let lookups = self.0.lock();
            let now = Instant::now();
            let known = lookups.known.get(&gift_id);
            let price = known.and_then(|known| known.price);
            if known.is_some_and(|known| now < known.refresh_at)
                || lookups.paused_until.is_some_and(|until| now < until)
            {
                return price;
            }
            price
        };

        match fetch(client, gift_id).await {
            Ok(price) => {
                self.insert(gift_id, price);
                price
            }
            Err(error) => {
                debug!(gift_id, %error, "Douyu gift price is not available");
                self.0.lock().paused_until = Some(Instant::now() + RETRY_INTERVAL);
                last_price
            }
        }
    }

    pub(super) fn insert(&self, gift_id: u64, price: Option<u64>) {
        let refresh_at = Instant::now() + REFRESH_INTERVAL;
        self.0
            .lock()
            .known
            .insert(gift_id, Known { price, refresh_at });
    }
}

#[derive(Deserialize)]
struct Response {
    data: GiftData,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GiftData {
    /// Missing for an unknown gift.
    #[serde(default)]
    gift_list: Vec<Gift>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gift {
    price_info: Price,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Price {
    price: u64,
    price_type: String,
}

async fn fetch(client: &Client, gift_id: u64) -> Result<Option<u64>> {
    let failed = |error| DanmakuError::connection(format!("gift lookup failed: {error}"));
    let body = client
        .get(GIFT_URL)
        .query(&[("gid", gift_id)])
        .header(reqwest::header::USER_AGENT, DEFAULT_UA)
        .header(reqwest::header::REFERER, "https://www.douyu.com/")
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?
        .bytes()
        .await
        .map_err(failed)?;
    parse(&body)
}

pub(super) fn parse(body: &[u8]) -> Result<Option<u64>> {
    let response: Response = serde_json::from_slice(body)
        .map_err(|error| DanmakuError::protocol(format!("gift lookup parse: {error}")))?;
    Ok(response
        .data
        .gift_list
        .into_iter()
        .map(|gift| gift.price_info)
        // The other currency, YUWAN, is earned by watching.
        .find(|price| price.price_type == "YUCHI")
        .map(|price| price.price))
}
