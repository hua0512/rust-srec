//! RFC 8259 valid JSON exporter compatible with DanmakuFactory's `[[],[],[...]]` schema.

use std::io::{self, Write};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::model::{DanmakuRecord, InputFormat, Pool, RecordPayload};
use crate::parser::special::format_special_payload;

/// Write `pool` as valid RFC 8259 JSON (`[[],[],[...]]`), returning the number of emitted records.
///
/// Blocked items are skipped when `config.output.save_blocked` is `false`; when `true`,
/// blocked danmaku are preserved using negative mode numbers.
pub(crate) fn write_json(pool: &Pool, config: &Config, out: &mut impl Write) -> Result<usize> {
    out.write_all(b"[[],[],[")?;

    let mut emitted = 0usize;
    let mut int_buf = itoa::Buffer::new();

    for item in &pool.items {
        if item.is_blocked() && !config.output.save_blocked {
            continue;
        }

        let (mode_val, owned_text): (i32, Option<String>) = match &item.payload {
            RecordPayload::Normal(mode) => {
                let raw = i32::from(mode.to_json_mode());
                (if item.is_blocked() { -raw } else { raw }, None)
            }
            RecordPayload::Special(sp) => {
                let mode = if item.is_blocked() { -7 } else { 7 };
                let payload = format_special_payload(
                    &sp.params,
                    pool.arena.get(item.text),
                    pool.arena.get(sp.font_name),
                );
                (mode, Some(payload))
            }
            RecordPayload::Code => (if item.is_blocked() { -8 } else { 8 }, None),
            RecordPayload::Unknown(m) => {
                let mode = if item.is_blocked() && *m > 0 { -*m } else { *m };
                (mode, None)
            }
            RecordPayload::SuperChat(_) | RecordPayload::Gift(_) | RecordPayload::Guard(_) => {
                continue;
            }
        };

        if emitted == 0 {
            out.write_all(b"\n")?;
        } else {
            out.write_all(b",\n")?;
        }

        let text = owned_text
            .as_deref()
            .unwrap_or_else(|| pool.arena.get(item.text));
        write_record(item, mode_val, text, &mut int_buf, out)?;
        emitted += 1;
    }

    if emitted > 0 {
        out.write_all(b"\n]]\n")?;
    } else {
        out.write_all(b"]]\n")?;
    }

    Ok(emitted)
}

fn write_record(
    item: &DanmakuRecord,
    mode_val: i32,
    text: &str,
    int_buf: &mut itoa::Buffer,
    out: &mut impl Write,
) -> Result<()> {
    out.write_all(b"{\"c\":\"")?;
    write_ms_as_secs(out, item.time_ms, int_buf)?;
    out.write_all(b",")?;
    out.write_all(int_buf.format(item.color & 0x00FF_FFFF).as_bytes())?;
    out.write_all(b",")?;
    out.write_all(int_buf.format(mode_val).as_bytes())?;
    out.write_all(b",")?;
    out.write_all(int_buf.format(item.fontsize).as_bytes())?;
    out.write_all(b"\",\"m\":")?;
    serde_json::to_writer(&mut *out, text).map_err(|err| {
        if err.is_io() {
            Error::Io(io::Error::other(err.to_string()))
        } else {
            Error::Parse {
                format: InputFormat::Json,
                detail: err.to_string(),
            }
        }
    })?;
    out.write_all(b"}")?;
    Ok(())
}

fn write_ms_as_secs(out: &mut impl Write, ms: i64, int_buf: &mut itoa::Buffer) -> io::Result<()> {
    let clamped = ms.max(0) as u64;
    let secs = clamped / 1000;
    let rem = (clamped % 1000) as u16;
    out.write_all(int_buf.format(secs).as_bytes())?;
    let frac = [
        b'.',
        b'0' + (rem / 100) as u8,
        b'0' + ((rem / 10) % 10) as u8,
        b'0' + (rem % 10) as u8,
    ];
    out.write_all(&frac)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use crate::config::ParseMode;
    use crate::model::{BlockReasons, NormalMode, TextSpan, TimeOffset, WHITE_RGB};
    use crate::parser::json::parse_json;

    use super::*;

    #[test]
    fn emits_valid_rfc8259_json_without_trailing_comma_and_round_trips() {
        let mut pool = Pool::default();
        let t0 = pool.arena.intern("Hello \"JSON\"\nLine2 \\ slash").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 1250,
            seq: 0,
            fontsize: 25,
            color: 0x00FF_0000,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: t0,
            payload: RecordPayload::Normal(NormalMode::R2L),
        })
        .unwrap();

        let t1 = pool.arena.intern("Top").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 3500,
            seq: 0,
            fontsize: 30,
            color: WHITE_RGB,
            blocked: BlockReasons::PRE_BLOCKED,
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: t1,
            payload: RecordPayload::Normal(NormalMode::Top),
        })
        .unwrap();

        let mut cfg = Config::default();
        cfg.parse.mode = ParseMode::Strict;

        let mut buf = Vec::new();
        let emitted = write_json(&pool, &cfg, &mut buf).unwrap();
        assert_eq!(emitted, 2);

        let json_str = String::from_utf8(buf).unwrap();
        let parsed_val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed_val[2].as_array().unwrap().len(), 2);

        let mut round_tripped = Pool::default();
        parse_json(
            &mut Cursor::new(json_str.as_bytes()),
            TimeOffset::ZERO,
            &cfg,
            &mut round_tripped,
        )
        .unwrap();
        assert_eq!(round_tripped.len(), 2);
        assert_eq!(
            round_tripped.arena.get(round_tripped.items[0].text),
            "Hello \"JSON\"\nLine2 \\ slash"
        );
        assert_eq!(round_tripped.items[0].color, 0x00FF_0000);
        assert!(
            round_tripped.items[1]
                .blocked
                .contains(BlockReasons::PRE_BLOCKED)
        );
        assert_eq!(
            round_tripped.items[1].payload,
            RecordPayload::Normal(NormalMode::Top)
        );

        let empty_pool = Pool::default();
        let mut empty_buf = Vec::new();
        let empty_emitted = write_json(&empty_pool, &Config::default(), &mut empty_buf).unwrap();
        assert_eq!(empty_emitted, 0);
        assert_eq!(String::from_utf8(empty_buf).unwrap(), "[[],[],[]]\n");
    }
}
