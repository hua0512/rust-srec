//! What a gift costs, in the platform's own coins and as an estimate in yuan.

use serde::{Deserialize, Serialize};

/// A currency viewers spend on gifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coin {
    /// 金瓜子, bought with money.
    BilibiliGold,
    /// 银瓜子, earned by watching.
    BilibiliSilver,
    /// 抖币, also called diamonds.
    DouyinDiamond,
    /// A hundredth of a 鱼翅 (fin). Some gifts cost less than one fin.
    DouyuFinCent,
    /// A hundredth of a 虎牙币. Many gifts cost less than one.
    HuyaCoinCent,
    /// 薯币.
    RedbookCoin,
    TiktokCoin,
    BigoDiamond,
    TwitchBit,
    /// 별풍선, the star balloon, which is itself the gift.
    SoopBalloon,
}

impl Coin {
    /// Name in recorded files.
    pub fn name(self) -> &'static str {
        match self {
            Self::BilibiliGold => "bilibili_gold",
            Self::BilibiliSilver => "bilibili_silver",
            Self::DouyinDiamond => "douyin_diamond",
            Self::DouyuFinCent => "douyu_fin_cent",
            Self::HuyaCoinCent => "huya_coin_cent",
            Self::RedbookCoin => "redbook_coin",
            Self::TiktokCoin => "tiktok_coin",
            Self::BigoDiamond => "bigo_diamond",
            Self::TwitchBit => "twitch_bit",
            Self::SoopBalloon => "soop_balloon",
        }
    }

    /// Price of one coin in thousandths of a yuan.
    ///
    /// Bilibili, Douyin, Douyu, Huya and Redbook sell their coins at these
    /// rates. The others are sold in other currencies, at prices that depend on
    /// the country, the shop and the amount; their rates are estimates. They
    /// are constants so that a gift has the same price in every recording.
    fn milli_yuan(self) -> u64 {
        match self {
            Self::BilibiliGold => 1,
            Self::BilibiliSilver => 0,
            Self::DouyinDiamond => 100,
            Self::DouyuFinCent => 10,
            Self::HuyaCoinCent => 10,
            Self::RedbookCoin => 100,
            // About US$0.0104 on the website.
            Self::TiktokCoin => 75,
            // About US$0.02.
            Self::BigoDiamond => 140,
            // US$1.40 for 100 on the website.
            Self::TwitchBit => 100,
            // ₩110 on the website.
            Self::SoopBalloon => 550,
        }
    }
}

/// What a viewer pays for one gift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GiftValue {
    pub coins: u64,
    pub coin: Coin,
}

impl GiftValue {
    pub fn new(coins: u64, coin: Coin) -> Self {
        Self { coins, coin }
    }

    /// What `count` of the gifts cost.
    pub(crate) fn times(self, count: u64) -> Self {
        Self::new(self.coins.saturating_mul(count), self.coin)
    }

    /// The price in thousandths of a yuan, the unit of `price` on the `<gift>`
    /// elements of Bilibili recordings. An estimate for most platforms, see
    /// [`Coin`].
    pub fn milli_yuan(self) -> u64 {
        self.coins.saturating_mul(self.coin.milli_yuan())
    }
}
