//! XML exporter emitting properly escaped `<d>`, `<sc>`, `<gift>`, and `<guard>` elements.

use std::io::{self, Write};

use crate::config::Config;
use crate::error::Result;
use crate::escape::write_xml_escaped;
use crate::model::{DEFAULT_GIFT_DURATION_MS, DanmakuRecord, Pool, RecordPayload};
use crate::parser::special::format_special_payload;

/// Write `pool` as a well-formed UTF-8 XML danmaku file, returning the number of emitted elements.
///
/// Blocked items are skipped when `config.output.save_blocked` is `false`; when `true`,
/// blocked `<d>` items are preserved using Bilibili's negative-mode convention.
pub(crate) fn write_xml(pool: &Pool, config: &Config, out: &mut impl Write) -> Result<usize> {
    out.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<i>\n")?;
    out.write_all(b"  <!-- rust-srec danmaku -->\n")?;

    let mut emitted = 0usize;
    let mut int_buf = itoa::Buffer::new();

    for item in &pool.items {
        if item.is_blocked() && !config.output.save_blocked {
            continue;
        }

        match &item.payload {
            RecordPayload::Normal(mode) => {
                let raw_mode = i32::from(mode.to_bilibili_xml_mode());
                let mode_val = if item.is_blocked() {
                    -raw_mode
                } else {
                    raw_mode
                };
                write_d_element(
                    pool,
                    item,
                    mode_val,
                    pool.arena.get(item.text),
                    &mut int_buf,
                    out,
                )?;
                emitted += 1;
            }
            RecordPayload::Special(sp) => {
                let mode_val = if item.is_blocked() { -7 } else { 7 };
                let payload = format_special_payload(
                    &sp.params,
                    pool.arena.get(item.text),
                    pool.arena.get(sp.font_name),
                );
                write_d_element(pool, item, mode_val, &payload, &mut int_buf, out)?;
                emitted += 1;
            }
            RecordPayload::Code => {
                let mode_val = if item.is_blocked() { -8 } else { 8 };
                write_d_element(
                    pool,
                    item,
                    mode_val,
                    pool.arena.get(item.text),
                    &mut int_buf,
                    out,
                )?;
                emitted += 1;
            }
            RecordPayload::Unknown(m) => {
                let mode_val = if item.is_blocked() && *m > 0 { -*m } else { *m };
                write_d_element(
                    pool,
                    item,
                    mode_val,
                    pool.arena.get(item.text),
                    &mut int_buf,
                    out,
                )?;
                emitted += 1;
            }
            RecordPayload::SuperChat(sc) => {
                out.write_all(b"  <sc ts=\"")?;
                write_ms_as_secs(out, item.time_ms, &mut int_buf)?;
                out.write_all(b"\"")?;
                write_user_uid_attrs(pool, item, &mut int_buf, out)?;
                out.write_all(b" price=\"")?;
                write_milli_as_yuan(out, sc.price_milli, &mut int_buf)?;
                out.write_all(b"\" time=\"")?;
                write_ms_as_secs_trimmed(out, sc.duration_ms, &mut int_buf)?;
                out.write_all(b"\">")?;
                write_xml_escaped(&mut *out, pool.arena.get(item.text))?;
                out.write_all(b"</sc>\n")?;
                emitted += 1;
            }
            RecordPayload::Gift(gift) => {
                out.write_all(b"  <gift ts=\"")?;
                write_ms_as_secs(out, item.time_ms, &mut int_buf)?;
                out.write_all(b"\"")?;
                write_user_uid_attrs(pool, item, &mut int_buf, out)?;
                out.write_all(b" giftname=\"")?;
                write_xml_escaped(&mut *out, pool.arena.get(gift.name))?;
                out.write_all(b"\" giftcount=\"")?;
                out.write_all(int_buf.format(gift.count).as_bytes())?;
                out.write_all(b"\" price=\"")?;
                out.write_all(int_buf.format(gift.price_milli).as_bytes())?;
                if gift.duration_ms != DEFAULT_GIFT_DURATION_MS {
                    out.write_all(b"\" time=\"")?;
                    write_ms_as_secs_trimmed(out, gift.duration_ms, &mut int_buf)?;
                }
                out.write_all(b"\"")?;
                let body = pool.arena.get(item.text);
                if body.is_empty() {
                    out.write_all(b"/>\n")?;
                } else {
                    out.write_all(b">")?;
                    write_xml_escaped(&mut *out, body)?;
                    out.write_all(b"</gift>\n")?;
                }
                emitted += 1;
            }
            RecordPayload::Guard(guard) => {
                out.write_all(b"  <guard ts=\"")?;
                write_ms_as_secs(out, item.time_ms, &mut int_buf)?;
                out.write_all(b"\"")?;
                write_user_uid_attrs(pool, item, &mut int_buf, out)?;
                out.write_all(b" level=\"")?;
                out.write_all(int_buf.format(guard.level.to_level_num()).as_bytes())?;
                out.write_all(b"\" count=\"")?;
                out.write_all(int_buf.format(guard.count).as_bytes())?;
                out.write_all(b"\" giftname=\"")?;
                write_xml_escaped(&mut *out, pool.arena.get(guard.name))?;
                out.write_all(b"\" price=\"")?;
                out.write_all(int_buf.format(guard.price_milli).as_bytes())?;
                out.write_all(b"\" time=\"")?;
                write_ms_as_secs_trimmed(out, guard.duration_ms, &mut int_buf)?;
                out.write_all(b"\"")?;
                let body = pool.arena.get(item.text);
                if body.is_empty() {
                    out.write_all(b"/>\n")?;
                } else {
                    out.write_all(b">")?;
                    write_xml_escaped(&mut *out, body)?;
                    out.write_all(b"</guard>\n")?;
                }
                emitted += 1;
            }
        }
    }

    out.write_all(b"</i>\n")?;
    Ok(emitted)
}

fn write_d_element(
    pool: &Pool,
    item: &DanmakuRecord,
    mode_val: i32,
    text: &str,
    int_buf: &mut itoa::Buffer,
    out: &mut impl Write,
) -> io::Result<()> {
    out.write_all(b"  <d p=\"")?;
    write_ms_as_secs(out, item.time_ms, int_buf)?;
    out.write_all(b",")?;
    out.write_all(int_buf.format(mode_val).as_bytes())?;
    out.write_all(b",")?;
    out.write_all(int_buf.format(item.fontsize).as_bytes())?;
    out.write_all(b",")?;
    out.write_all(int_buf.format(item.color & 0x00FF_FFFF).as_bytes())?;
    out.write_all(b",0,0,")?;
    if !item.user_id_raw.is_empty() {
        write_xml_escaped(&mut *out, pool.arena.get(item.user_id_raw))?;
    } else if let Some(uid) = item.user_uid {
        out.write_all(int_buf.format(uid).as_bytes())?;
    } else {
        out.write_all(b"0")?;
    }
    out.write_all(b",")?;
    out.write_all(int_buf.format(item.seq).as_bytes())?;
    out.write_all(b"\"")?;

    write_user_uid_attrs(pool, item, int_buf, out)?;

    out.write_all(b">")?;
    write_xml_escaped(&mut *out, text)?;
    out.write_all(b"</d>\n")
}

fn write_user_uid_attrs(
    pool: &Pool,
    item: &DanmakuRecord,
    int_buf: &mut itoa::Buffer,
    out: &mut impl Write,
) -> io::Result<()> {
    if item.has_user && !item.user_name.is_empty() {
        out.write_all(b" user=\"")?;
        write_xml_escaped(&mut *out, pool.arena.get(item.user_name))?;
        out.write_all(b"\"")?;
    }
    if let Some(uid) = item.user_uid {
        out.write_all(b" uid=\"")?;
        out.write_all(int_buf.format(uid).as_bytes())?;
        out.write_all(b"\"")?;
    } else if !item.user_id_raw.is_empty() {
        out.write_all(b" uid=\"")?;
        write_xml_escaped(&mut *out, pool.arena.get(item.user_id_raw))?;
        out.write_all(b"\"")?;
    }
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

fn write_ms_as_secs_trimmed(
    out: &mut impl Write,
    ms: i64,
    int_buf: &mut itoa::Buffer,
) -> io::Result<()> {
    let clamped = ms.max(0) as u64;
    let secs = clamped / 1000;
    let rem = (clamped % 1000) as u16;
    out.write_all(int_buf.format(secs).as_bytes())?;
    if rem != 0 {
        let frac = [
            b'.',
            b'0' + (rem / 100) as u8,
            b'0' + ((rem / 10) % 10) as u8,
            b'0' + (rem % 10) as u8,
        ];
        let mut end = 4;
        while end > 2 && frac[end - 1] == b'0' {
            end -= 1;
        }
        out.write_all(&frac[..end])?;
    }
    Ok(())
}

fn write_milli_as_yuan(
    out: &mut impl Write,
    milli: i64,
    int_buf: &mut itoa::Buffer,
) -> io::Result<()> {
    write_ms_as_secs_trimmed(out, milli, int_buf)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use crate::config::ParseMode;
    use crate::model::{
        BASELINE_FONT_SIZE, BlockReasons, DEFAULT_GUARD_DURATION_MS, GiftRecord, GuardLevel,
        GuardRecord, NormalMode, SpecialParams, SpecialRecord, SuperChat, TextSpan, TimeOffset,
        WHITE_RGB,
    };
    use crate::parser::xml::parse_xml;

    use super::*;

    #[test]
    fn round_trips_xml_all_event_types_and_escapes_special_chars() {
        let mut pool = Pool::default();
        let t0 = pool.arena.intern("A < B & \"C\" 'D' &#65;\x01").unwrap();
        let u0 = pool.arena.intern("Alice & Co").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 1500,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: 0x00FF_0000,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: Some(12345),
            user_id_raw: TextSpan::EMPTY,
            user_name: u0,
            text: t0,
            payload: RecordPayload::Normal(NormalMode::R2L),
        })
        .unwrap();

        let sp_text = pool.arena.intern("M7 \"quote\"\nLine2").unwrap();
        let sp_font = pool.arena.intern("SimHei").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 2500,
            seq: 0,
            fontsize: 36,
            color: WHITE_RGB,
            blocked: BlockReasons::PRE_BLOCKED,
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: sp_text,
            payload: RecordPayload::Special(Box::new(SpecialRecord {
                params: SpecialParams {
                    exist_ms: 4000,
                    move_ms: 500,
                    pause_ms: 100,
                    start_x: 0.1,
                    start_y: 0.2,
                    end_x: 0.8,
                    end_y: 0.2,
                    fade_start: 0,
                    fade_end: 127,
                    fr_y: -10,
                    fr_z: 20,
                },
                font_name: sp_font,
            })),
        })
        .unwrap();

        let sc_text = pool.arena.intern("SuperChat <3").unwrap();
        let sc_user = pool.arena.intern("Carol").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 3000,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: Some(99),
            user_id_raw: TextSpan::EMPTY,
            user_name: sc_user,
            text: sc_text,
            payload: RecordPayload::SuperChat(SuperChat {
                price_milli: 20_000_000,
                duration_ms: 60_000,
            }),
        })
        .unwrap();

        let gift_name = pool.arena.intern("Rocket").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 4000,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Gift(GiftRecord {
                name: gift_name,
                count: 2,
                price_milli: 5000,
                duration_ms: 8_500,
            }),
        })
        .unwrap();

        let guard_name = pool.arena.intern("总督").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 5000,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Guard(GuardRecord {
                name: guard_name,
                level: GuardLevel::Governor,
                count: 1,
                price_milli: 19_998_000,
                duration_ms: DEFAULT_GUARD_DURATION_MS,
            }),
        })
        .unwrap();

        let mut cfg = Config::default();
        cfg.parse.mode = ParseMode::Strict;

        let mut buf = Vec::new();
        let emitted = write_xml(&pool, &cfg, &mut buf).unwrap();
        assert_eq!(emitted, 5);
        let xml_str = String::from_utf8(buf).unwrap();
        assert!(xml_str.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<i>\n"));
        assert!(!xml_str.contains('\x01'));

        let mut round_tripped = Pool::default();
        parse_xml(
            &mut Cursor::new(xml_str.as_bytes()),
            TimeOffset::ZERO,
            &cfg,
            &mut round_tripped,
        )
        .unwrap();
        assert_eq!(round_tripped.len(), 5);
        assert_eq!(
            round_tripped.arena.get(round_tripped.items[0].text),
            "A < B & \"C\" 'D' &#65;"
        );
        assert_eq!(
            round_tripped.arena.get(round_tripped.items[0].user_name),
            "Alice & Co"
        );
        assert!(
            round_tripped.items[1]
                .blocked
                .contains(BlockReasons::PRE_BLOCKED)
        );
        assert_eq!(
            round_tripped.arena.get(round_tripped.items[1].text),
            "M7 \"quote\"\nLine2"
        );
        assert_eq!(
            round_tripped.items[2].payload,
            RecordPayload::SuperChat(SuperChat {
                price_milli: 20_000_000,
                duration_ms: 60_000,
            })
        );
        assert_eq!(
            round_tripped.items[3].payload,
            RecordPayload::Gift(GiftRecord {
                name: round_tripped.items[3].payload_gift_name(),
                count: 2,
                price_milli: 5000,
                duration_ms: 8_500,
            })
        );
        assert!(matches!(
            round_tripped.items[4].payload,
            RecordPayload::Guard(_)
        ));

        cfg.output.save_blocked = false;
        let mut unblocked_buf = Vec::new();
        let unblocked_emitted = write_xml(&pool, &cfg, &mut unblocked_buf).unwrap();
        assert_eq!(unblocked_emitted, 4);
    }

    trait GiftNameHelper {
        fn payload_gift_name(&self) -> TextSpan;
    }
    impl GiftNameHelper for DanmakuRecord {
        fn payload_gift_name(&self) -> TextSpan {
            match self.payload {
                RecordPayload::Gift(g) => g.name,
                _ => TextSpan::EMPTY,
            }
        }
    }
}
