//! Writes danmu messages in Bilibili's danmu XML format.
//!
//! Chat uses the `<d>` element of Bilibili's own files:
//! ```xml
//! <d p="{time},{mode},{size},{color},{timestamp},{pool},{user_hash},{row_id}" user="{username}">{text}</d>
//! ```
//!
//! - `time`: seconds from the start of the segment, with 3 decimal places
//! - `mode`: 1 = scrolling, 4 = bottom, 5 = top
//! - `size`: font size, 25 for live chat
//! - `color`: decimal RGB
//! - `timestamp`: Unix time the message was sent, in milliseconds
//! - `pool`: 0 = normal
//! - `user_hash`: CRC32 of the sender's user id in hexadecimal, without leading
//!   zeros
//! - `row_id`: position of the message in the file
//!
//! `<gift>`, `<sc>` (super chat) and `<guard>` (上舰, a channel membership) are
//! the elements live recorders add for paid messages. Their attributes keep the
//! names and units other tools read: `price` is in thousandths of a yuan on
//! `<gift>` and `<guard>`, and in yuan on `<sc>`. `coins` and `coin` give the
//! exact cost of one gift in the platform's own currency, and are left out when
//! it is unknown.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use tokio::fs::File;
use tokio::io::{AsyncWriteExt, BufWriter};

/// Capacity of the in-memory buffer in front of the XML file. A flush batch
/// from `CollectionRunner::flush_buffer` is at most `MAX_BUFFER_SIZE` messages
/// of a few hundred bytes each, so one batch fits without an intermediate
/// write.
const FILE_BUFFER_CAPACITY: usize = 64 * 1024;

use crate::danmaku::error::Result;
use crate::danmaku::message::{ChatPosition, DanmuMessage, DanmuType};

/// Default font size for danmu display.
const DEFAULT_FONT_SIZE: u32 = 25;

/// Default color (white) as decimal RGB.
const DEFAULT_COLOR: u32 = 16777215;

/// Default danmu pool (normal pool).
const DEFAULT_POOL: u8 = 0;

/// Elements that start every Bilibili danmu file. Live recordings have no video
/// id, so their values are placeholders.
const STANDARD_ELEMENTS: &str = "  <chatserver>chat.bilibili.com</chatserver>\n  <chatid>0</chatid>\n  <mission>0</mission>\n  <maxlimit>1000</maxlimit>\n  <state>0</state>\n  <real_name>0</real_name>\n  <source>0</source>\n";

/// XML writer for danmu messages.
///
/// This writer creates XML files in Bilibili-compatible format suitable for
/// video players that support danmu overlay. Timestamps are written as offsets
/// from the segment start time, making them suitable for video synchronization.
pub struct XmlDanmuWriter {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    message_count: u64,
    /// The start time of the current segment.
    /// Timestamps are written as second offsets from this time.
    segment_start_time: Timestamp,
    /// Optional header comments (metadata).
    header_comments: Vec<String>,
}

impl XmlDanmuWriter {
    /// Creates the file at `path` and writes the XML header, with
    /// `header_comments` as comments in it. Message times are written relative
    /// to `segment_start_time`.
    pub async fn create(
        path: &Path,
        segment_start_time: Timestamp,
        header_comments: Vec<String>,
    ) -> Result<Self> {
        let file = BufWriter::with_capacity(FILE_BUFFER_CAPACITY, File::create(path).await?);
        let mut writer = Self {
            path: path.to_path_buf(),
            file: Some(file),
            message_count: 0,
            segment_start_time,
            header_comments,
        };

        // Write XML header
        writer.write_header().await?;

        Ok(writer)
    }

    /// Get the output path of this writer.
    pub fn output_path(&self) -> &Path {
        &self.path
    }

    /// Get the number of messages written so far.
    pub fn message_count(&self) -> u64 {
        self.message_count
    }

    async fn write_header(&mut self) -> Result<()> {
        if let Some(file) = &mut self.file {
            file.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")
                .await?;
            for comment in &self.header_comments {
                let comment_xml = format!("<!-- {} -->\n", sanitize_xml_comment(comment));
                file.write_all(comment_xml.as_bytes()).await?;
            }
            self.header_comments.clear();
            file.write_all(b"<i>\n").await?;
            file.write_all(STANDARD_ELEMENTS.as_bytes()).await?;
        }
        Ok(())
    }

    /// Write a danmu message to the XML file, in the format described in the
    /// module documentation.
    pub async fn write_message(&mut self, message: &DanmuMessage) -> Result<()> {
        if let Some(file) = &mut self.file {
            let offset_ms = message
                .timestamp
                .duration_since(self.segment_start_time)
                .as_millis()
                .max(0);
            let offset_secs = offset_ms as f64 / 1000.0;
            let unix_timestamp_ms = message.timestamp.as_millisecond();
            let row_id = self.message_count + 1;

            let xml = match message.message_type {
                DanmuType::Gift => match metadata_u64(message, "guard_level") {
                    Some(level) => guard_to_xml(message, level, offset_secs, unix_timestamp_ms),
                    None => gift_to_xml(message, offset_secs, unix_timestamp_ms),
                },
                DanmuType::SuperChat => super_chat_to_xml(message, offset_secs, unix_timestamp_ms),
                _ => format!(
                    "  <d p=\"{:.3},{},{},{},{},{},{},{}\" user=\"{}\">{}</d>\n",
                    offset_secs,
                    bilibili_mode(message),
                    DEFAULT_FONT_SIZE,
                    message.rgb_color().unwrap_or(DEFAULT_COLOR),
                    unix_timestamp_ms,
                    DEFAULT_POOL,
                    escape_xml(&user_hash(message)),
                    row_id,
                    escape_xml(&message.username),
                    escape_xml(&message.content),
                ),
            };
            file.write_all(xml.as_bytes()).await?;
            self.message_count += 1;
        }
        Ok(())
    }

    /// Hand everything buffered so far to the operating system.
    ///
    /// `write_message` only appends to the in-memory buffer; callers that
    /// write messages in batches (`CollectionRunner::flush_buffer`) call this
    /// once per batch so the file grows in one write per batch instead of one
    /// per message.
    pub async fn flush(&mut self) -> Result<()> {
        if let Some(file) = &mut self.file {
            file.flush().await?;
        }
        Ok(())
    }

    /// Finalize the XML file by writing the closing tag.
    ///
    /// This should be called when all messages have been written.
    pub async fn finalize(&mut self) -> Result<()> {
        if let Some(file) = &mut self.file {
            file.write_all(b"</i>\n").await?;
            file.flush().await?;
        }
        self.file = None;
        Ok(())
    }
}

/// `finalize` is async and cannot run here, so a writer dropped with its file
/// still open leaves the XML without its closing `</i>`. Callers are expected
/// to finalize on every exit path (as `CollectionRunner::shutdown` does); this
/// makes the omission loud instead of producing a silently truncated file.
impl Drop for XmlDanmuWriter {
    fn drop(&mut self) {
        if self.file.is_some() {
            tracing::warn!(
                path = %self.path.display(),
                messages = self.message_count,
                "XmlDanmuWriter dropped without finalize; the file is missing its closing tag"
            );
        }
    }
}

/// Bilibili display mode of a message written as `<d>`.
fn bilibili_mode(message: &DanmuMessage) -> u8 {
    match message.message_type {
        DanmuType::System => 4,
        DanmuType::Subscription => 5,
        _ => match message.position {
            ChatPosition::Scroll => 1,
            ChatPosition::Bottom => 4,
            ChatPosition::Top => 5,
        },
    }
}

/// The sender's hash, which providers set as `user_hash` when the platform
/// hides the user id.
fn user_hash(message: &DanmuMessage) -> Cow<'_, str> {
    match metadata(message, "user_hash").and_then(|hash| hash.as_str()) {
        Some(hash) => Cow::Borrowed(hash),
        None => Cow::Owned(format!("{:x}", crc32_hash(&message.user_id))),
    }
}

fn metadata<'a>(message: &'a DanmuMessage, key: &str) -> Option<&'a serde_json::Value> {
    message.metadata.as_ref()?.get(key)
}

fn metadata_u64(message: &DanmuMessage, key: &str) -> Option<u64> {
    metadata(message, key)?.as_u64()
}

fn gift_name(message: &DanmuMessage) -> &str {
    metadata(message, "gift_name")
        .and_then(|name| name.as_str())
        .unwrap_or("")
}

/// The price of one gift in thousandths of a yuan, 0 when it is unknown, and the
/// `coins` and `coin` attributes.
fn gift_cost(message: &DanmuMessage) -> (u64, String) {
    message.gift_value.map_or_else(Default::default, |value| {
        (
            value.milli_yuan(),
            format!(" coins=\"{}\" coin=\"{}\"", value.coins, value.coin.name()),
        )
    })
}

fn gift_to_xml(message: &DanmuMessage, ts: f64, timestamp_ms: i64) -> String {
    let (price, coins) = gift_cost(message);
    format!(
        "  <gift ts=\"{:.3}\" giftname=\"{}\" giftcount=\"{}\" price=\"{}\" user=\"{}\" uid=\"{}\" timestamp=\"{}\"{}></gift>\n",
        ts,
        escape_xml(gift_name(message)),
        metadata_u64(message, "gift_count").unwrap_or(0),
        price,
        escape_xml(&message.username),
        escape_xml(&message.user_id),
        timestamp_ms,
        coins,
    )
}

fn guard_to_xml(message: &DanmuMessage, level: u64, ts: f64, timestamp_ms: i64) -> String {
    let (price, coins) = gift_cost(message);
    format!(
        "  <guard ts=\"{:.3}\" user=\"{}\" uid=\"{}\" level=\"{}\" count=\"{}\" giftname=\"{}\" price=\"{}\" timestamp=\"{}\"{}></guard>\n",
        ts,
        escape_xml(&message.username),
        escape_xml(&message.user_id),
        level,
        metadata_u64(message, "gift_count").unwrap_or(1),
        escape_xml(gift_name(message)),
        price,
        timestamp_ms,
        coins,
    )
}

fn super_chat_to_xml(message: &DanmuMessage, ts: f64, timestamp_ms: i64) -> String {
    format!(
        "  <sc ts=\"{:.3}\" user=\"{}\" uid=\"{}\" price=\"{}\" time=\"{}\" timestamp=\"{}\">{}</sc>\n",
        ts,
        escape_xml(&message.username),
        escape_xml(&message.user_id),
        metadata_u64(message, "price").unwrap_or(0),
        metadata_u64(message, "keep_time").unwrap_or(0),
        timestamp_ms,
        escape_xml(message.content.trim()),
    )
}

/// Escape markup and remove characters forbidden by XML 1.0's `Char` production.
///
/// Borrows the input when it contains nothing to escape, which is the common
/// case for usernames and chat content.
fn escape_xml(s: &str) -> Cow<'_, str> {
    if !s.contains(['&', '<', '>', '"', '\'']) && s.chars().all(is_xml_char) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        if !is_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    Cow::Owned(out)
}

fn is_xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

fn sanitize_xml_comment(s: &str) -> Cow<'_, str> {
    if s.chars().all(is_xml_char) && !s.contains("--") && !s.ends_with('-') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars().filter(|ch| is_xml_char(*ch)) {
        // Process hyphens after filtering: removing a forbidden character can
        // itself join two hyphens, and replacing nonoverlapping pairs misses triples.
        if ch == '-' && out.ends_with('-') {
            out.push(' ');
        }
        out.push(ch);
    }
    if out.ends_with('-') {
        out.push(' ');
    }
    Cow::Owned(out)
}

/// Calculate CRC32 hash of a string.
///
/// Uses the standard CRC32 (IEEE) polynomial.
fn crc32_hash(s: &str) -> u32 {
    // CRC32 lookup table (IEEE polynomial 0xEDB88320)
    const CRC32_TABLE: [u32; 256] = generate_crc32_table();

    let mut crc: u32 = 0xFFFFFFFF;
    for byte in s.bytes() {
        let index = ((crc ^ (byte as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[index];
    }
    !crc
}

/// Generate CRC32 lookup table at compile time.
const fn generate_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let polynomial: u32 = 0xEDB88320;

    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ polynomial;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::danmaku::{Coin, GiftValue};

    #[test]
    fn test_escape_xml() {
        assert_eq!(escape_xml("hello"), "hello");
        assert_eq!(escape_xml("<script>"), "&lt;script&gt;");
        assert_eq!(escape_xml("a & b"), "a &amp; b");
        assert_eq!(escape_xml("\"quoted\""), "&quot;quoted&quot;");
    }

    #[test]
    fn xml_character_filter_preserves_allowed_whitespace_and_unicode() {
        assert!(roxmltree::Document::parse("<i>\0</i>").is_err());
        assert!(roxmltree::Document::parse("<!--bad--comment--><i/>").is_err());
        assert_eq!(escape_xml("\0\u{1}\u{b}\u{c}\u{1f}\u{fffe}\u{ffff}"), "");
        let valid = "中😀é\t\n\r\u{7f}\u{e000}\u{10ffff}";
        assert!(matches!(escape_xml(valid), Cow::Borrowed(_)));
        assert_eq!(escape_xml(valid), valid);
        for comment in ["--", "---", "---->", "ends-", "-\0-", "x\u{fffe}y"] {
            let sanitized = sanitize_xml_comment(comment);
            assert!(!sanitized.contains("--"));
            assert!(!sanitized.ends_with('-'));
            roxmltree::Document::parse(&format!("<!--{sanitized}--><i/>")).unwrap();
        }
    }

    #[tokio::test]
    async fn xml_writer_emits_strictly_parseable_chat_gift_superchat_and_comments() {
        let path =
            std::env::temp_dir().join(format!("danmu-integrity-{}.xml", uuid::Uuid::new_v4()));
        let start = Timestamp::now();
        let mut writer = XmlDanmuWriter::create(
            &path,
            start,
            vec![
                "metadata--- --> ends-".to_owned(),
                "-\0-\u{fffe}".to_owned(),
            ],
        )
        .await
        .unwrap();
        for message in [
            DanmuMessage::chat("1", "u", "A\0&B\u{fffe}", "x\u{1}<中😀\nend"),
            DanmuMessage::gift("2", "u\u{b}&", "A\0&B\u{fffe}", "g\u{ffff}<", 2),
            DanmuMessage::super_chat("3", "u\u{c}&", "A\0&B\u{fffe}", "x\u{1}<中😀\nend", 3),
        ] {
            writer
                .write_message(&message.with_timestamp(start))
                .await
                .unwrap();
        }
        writer.finalize().await.unwrap();
        let xml = tokio::fs::read_to_string(&path).await.unwrap();
        tokio::fs::remove_file(&path).await.unwrap();
        let document = roxmltree::Document::parse(&xml).expect("writer emits well-formed XML 1.0");
        let nodes: Vec<_> = document
            .root_element()
            .children()
            .filter(|node| ["d", "gift", "sc"].contains(&node.tag_name().name()))
            .collect();
        assert_eq!(nodes.len(), 3);
        for node in &nodes {
            assert_eq!(node.attribute("user"), Some("A&B"));
        }
        assert_eq!(nodes[0].text(), Some("x<中😀\nend"));
        assert_eq!(nodes[1].attribute("giftname"), Some("g<"));
        assert_eq!(nodes[1].attribute("uid"), Some("u&"));
        assert_eq!(nodes[2].text(), Some("x<中😀\nend"));
    }

    #[test]
    fn test_crc32_hash() {
        // Test known CRC32 values
        assert_eq!(crc32_hash(""), 0);
        assert_eq!(crc32_hash("123456"), 0x0972D361);
        assert_eq!(crc32_hash("test"), 0xD87F7E0C);
    }

    #[tokio::test]
    async fn writes_the_elements_of_a_bilibili_recording() {
        let path =
            std::env::temp_dir().join(format!("rust-srec-xml-writer-{}.xml", uuid::Uuid::new_v4()));
        let start = Timestamp::from_second(1_700_000_000).unwrap();
        let mut writer = XmlDanmuWriter::create(&path, start, vec!["rust-srec".to_owned()])
            .await
            .unwrap();
        let messages = [
            // The CRC32 of this user id starts with a zero.
            DanmuMessage::chat("1", "123456", "Ann", "hi")
                .with_color("#FF0000")
                .with_position(ChatPosition::Bottom),
            DanmuMessage::chat("2", "f44d46a4", "B***", "hello")
                .with_metadata("user_hash", "f44d46a4".into()),
            DanmuMessage::gift("3", "7", "Cat", "Kiss me", 2)
                .with_gift_value(GiftValue::new(500, Coin::BigoDiamond)),
            DanmuMessage::gift("4", "7", "Cat", "Unknown", 1),
            DanmuMessage::gift("5", "8", "Dan", "舰长", 1)
                .with_metadata("guard_level", 3.into())
                .with_gift_value(GiftValue::new(138_000, Coin::BilibiliGold)),
            DanmuMessage::super_chat("6", "9", "Eve", "Hello", 30).with_super_chat_keep_time(60),
        ];
        for message in messages {
            let message = message.with_timestamp(start + jiff::SignedDuration::from_millis(1500));
            writer.write_message(&message).await.unwrap();
        }
        writer.finalize().await.unwrap();
        let xml = tokio::fs::read_to_string(&path).await.unwrap();
        tokio::fs::remove_file(&path).await.unwrap();

        assert_eq!(
            xml,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- rust-srec -->
<i>
  <chatserver>chat.bilibili.com</chatserver>
  <chatid>0</chatid>
  <mission>0</mission>
  <maxlimit>1000</maxlimit>
  <state>0</state>
  <real_name>0</real_name>
  <source>0</source>
  <d p="1.500,4,25,16711680,1700000001500,0,972d361,1" user="Ann">hi</d>
  <d p="1.500,1,25,16777215,1700000001500,0,f44d46a4,2" user="B***">hello</d>
  <gift ts="1.500" giftname="Kiss me" giftcount="2" price="70000" user="Cat" uid="7" timestamp="1700000001500" coins="500" coin="bigo_diamond"></gift>
  <gift ts="1.500" giftname="Unknown" giftcount="1" price="0" user="Cat" uid="7" timestamp="1700000001500"></gift>
  <guard ts="1.500" user="Dan" uid="8" level="3" count="1" giftname="舰长" price="138000" timestamp="1700000001500" coins="138000" coin="bilibili_gold"></guard>
  <sc ts="1.500" user="Eve" uid="9" price="30" time="60" timestamp="1700000001500">Hello</sc>
</i>
"#
        );
    }
}
