//! Read-only timing inspection for single- and multi-track fMP4 segments.
//!
//! Reads track timescales and default sample durations from `moov` and computes
//! per-track media decode time spans (`tfdt` + `trun` sample durations) across
//! all `moof` fragments in a media segment without touching `mdat`.

use std::collections::HashMap;

use bytes::Bytes;

use crate::box_utils::{box_at, find_first_box};

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        data.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn read_u64(data: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_be_bytes(
        data.get(offset..offset.checked_add(8)?)?.try_into().ok()?,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackKind {
    Video,
    Audio,
}

#[derive(Debug, Clone, Copy)]
struct TrackTiming {
    kind: TrackKind,
    timescale: u32,
    default_sample_duration: u32,
}

/// Nanosecond media decode-time span (`[start_ns, end_ns]`) of one track inside
/// a media segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackTimeSpan {
    pub start_ns: u128,
    pub end_ns: u128,
}

impl TrackTimeSpan {
    fn extend(&mut self, other: Self) {
        self.start_ns = self.start_ns.min(other.start_ns);
        self.end_ns = self.end_ns.max(other.end_ns);
    }
}

/// Per-track media timing spans observed in one fMP4 media segment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SegmentTiming {
    pub video: Option<TrackTimeSpan>,
    pub audio: Option<TrackTimeSpan>,
}

impl SegmentTiming {
    pub fn is_empty(&self) -> bool {
        self.video.is_none() && self.audio.is_none()
    }
}

/// Track timing metadata parsed once from an fMP4 initialization segment.
#[derive(Debug, Clone, Default)]
pub struct InitTiming {
    tracks: HashMap<u32, TrackTiming>,
}

impl InitTiming {
    /// Parse `moov` track timescales (`mdhd`) and default sample durations
    /// (`mvex/trex`) for video and audio tracks.
    ///
    /// Unknown sibling boxes and non-A/V tracks (subtitles, metadata) are
    /// ignored; malformed boxes fail closed (`None`) without panicking.
    pub fn from_init(data: &Bytes) -> Option<Self> {
        let moov = find_first_box(data, 0, data.len(), *b"moov")?;
        let mut tracks = HashMap::new();
        let mut offset = moov.body_start;
        while offset < moov.end {
            let Some(item) = box_at(data, offset, moov.end) else {
                break;
            };
            offset = item.end;
            if item.fourcc != *b"trak" {
                continue;
            }
            let Some((id, kind, timescale)) = parse_trak_timing(data, item.body_start, item.end)
            else {
                continue;
            };
            tracks.insert(
                id,
                TrackTiming {
                    kind,
                    timescale,
                    default_sample_duration: 0,
                },
            );
        }

        if let Some(mvex) = find_first_box(data, moov.body_start, moov.end, *b"mvex") {
            let mut mvex_offset = mvex.body_start;
            while mvex_offset < mvex.end {
                let Some(item) = box_at(data, mvex_offset, mvex.end) else {
                    break;
                };
                mvex_offset = item.end;
                if item.fourcc != *b"trex" {
                    continue;
                }
                // ISO/IEC 14496-12 §8.8.3 TrackExtendsBox:
                // 4 v/flags + 4 track_id + 4 default_sample_description_index +
                // 4 default_sample_duration
                let body = &data[item.body_start..item.end];
                if let (Some(id), Some(default_dur)) = (read_u32(body, 4), read_u32(body, 12))
                    && let Some(track) = tracks.get_mut(&id)
                {
                    track.default_sample_duration = default_dur;
                }
            }
        }

        (!tracks.is_empty()).then_some(Self { tracks })
    }

    /// Inspect all `moof` fragments in `data` and return the combined decode
    /// time spans for video and audio tracks.
    pub fn probe_segment(&self, data: &Bytes) -> SegmentTiming {
        let mut timing = SegmentTiming::default();
        let mut offset = 0;
        while offset < data.len() {
            let Some(top) = box_at(data, offset, data.len()) else {
                break;
            };
            offset = top.end;
            if top.fourcc != *b"moof" {
                continue;
            }
            let mut traf_offset = top.body_start;
            while traf_offset < top.end {
                let Some(child) = box_at(data, traf_offset, top.end) else {
                    break;
                };
                traf_offset = child.end;
                if child.fourcc != *b"traf" {
                    continue;
                }
                if let Some((kind, span)) = self.probe_traf(data, child.body_start, child.end) {
                    let slot = match kind {
                        TrackKind::Video => &mut timing.video,
                        TrackKind::Audio => &mut timing.audio,
                    };
                    match slot {
                        Some(existing) => existing.extend(span),
                        None => *slot = Some(span),
                    }
                }
            }
        }
        timing
    }

    fn probe_traf(
        &self,
        data: &Bytes,
        start: usize,
        end: usize,
    ) -> Option<(TrackKind, TrackTimeSpan)> {
        let tfhd = find_first_box(data, start, end, *b"tfhd")?;
        let tfhd_body = &data[tfhd.body_start..tfhd.end];
        let vflags = read_u32(tfhd_body, 0)?;
        if (vflags >> 24) != 0 {
            return None;
        }
        let flags = vflags & 0x00ff_ffff;
        let track_id = read_u32(tfhd_body, 4)?;
        let track = self.tracks.get(&track_id)?;

        // ISO/IEC 14496-12 §8.8.7 TrackFragmentHeaderBox optional field order.
        let mut field = 8usize;
        if flags & 0x000001 != 0 {
            field = field.checked_add(8)?;
        }
        if flags & 0x000002 != 0 {
            field = field.checked_add(4)?;
        }
        let default_duration = if flags & 0x000008 != 0 {
            read_u32(tfhd_body, field)?
        } else {
            track.default_sample_duration
        };

        // ISO/IEC 14496-12 §8.8.12 TrackFragmentBaseMediaDecodeTimeBox.
        let tfdt = find_first_box(data, start, end, *b"tfdt")?;
        let tfdt_body = &data[tfdt.body_start..tfdt.end];
        let base_decode_time: u64 = match *tfdt_body.first()? {
            0 => u64::from(read_u32(tfdt_body, 4)?),
            1 => read_u64(tfdt_body, 4)?,
            _ => return None,
        };

        // Sum durations across all `trun` boxes in this `traf` (§8.8.8).
        let mut total_duration_ticks = 0u64;
        let mut child_offset = start;
        while child_offset < end {
            let Some(child) = box_at(data, child_offset, end) else {
                break;
            };
            child_offset = child.end;
            if child.fourcc != *b"trun" {
                continue;
            }
            if let Some(dur) =
                parse_trun_duration(&data[child.body_start..child.end], default_duration)
            {
                total_duration_ticks = total_duration_ticks.saturating_add(dur);
            }
        }

        let timescale = u128::from(track.timescale);
        let start_ns = u128::from(base_decode_time).saturating_mul(1_000_000_000) / timescale;
        let end_ticks =
            u128::from(base_decode_time).saturating_add(u128::from(total_duration_ticks));
        let end_ns = end_ticks.saturating_mul(1_000_000_000) / timescale;

        Some((track.kind, TrackTimeSpan { start_ns, end_ns }))
    }
}

fn parse_trak_timing(data: &Bytes, start: usize, end: usize) -> Option<(u32, TrackKind, u32)> {
    // ISO/IEC 14496-12 §8.3.2 TrackHeaderBox.
    let tkhd = find_first_box(data, start, end, *b"tkhd")?;
    let tkhd_body = &data[tkhd.body_start..tkhd.end];
    let track_id = read_u32(
        tkhd_body,
        match *tkhd_body.first()? {
            0 => 12,
            1 => 20,
            _ => return None,
        },
    )?;

    let mdia = find_first_box(data, start, end, *b"mdia")?;

    // ISO/IEC 14496-12 §8.4.3 HandlerBox.
    let hdlr = find_first_box(data, mdia.body_start, mdia.end, *b"hdlr")?;
    let handler = data.get(hdlr.body_start..hdlr.end)?.get(8..12)?;
    let kind = match handler {
        b"vide" => TrackKind::Video,
        b"soun" => TrackKind::Audio,
        _ => return None,
    };

    // ISO/IEC 14496-12 §8.4.2 MediaHeaderBox.
    let mdhd = find_first_box(data, mdia.body_start, mdia.end, *b"mdhd")?;
    let mdhd_body = &data[mdhd.body_start..mdhd.end];
    let timescale = read_u32(
        mdhd_body,
        match *mdhd_body.first()? {
            0 => 12,
            1 => 20,
            _ => return None,
        },
    )?;
    if timescale == 0 {
        return None;
    }

    Some((track_id, kind, timescale))
}

fn parse_trun_duration(body: &[u8], default_duration: u32) -> Option<u64> {
    let vflags = read_u32(body, 0)?;
    if (vflags >> 24) > 1 {
        return None;
    }
    let flags = vflags & 0x00ff_ffff;
    let sample_count = read_u32(body, 4)?;
    let mut field = 8usize;
    if flags & 0x000001 != 0 {
        field = field.checked_add(4)?;
    }
    if flags & 0x000004 != 0 {
        field = field.checked_add(4)?;
    }
    if field > body.len() {
        return None;
    }

    let has_sample_duration = flags & 0x000100 != 0;
    let row_stride = [0x000100, 0x000200, 0x000400, 0x000800]
        .into_iter()
        .filter(|flag| flags & flag != 0)
        .count()
        * 4;

    if row_stride > 0 {
        let rows_bytes = usize::try_from(sample_count)
            .ok()?
            .checked_mul(row_stride)?;
        if field.checked_add(rows_bytes)? > body.len() {
            return None;
        }
    }

    if !has_sample_duration {
        return Some(u64::from(sample_count).saturating_mul(u64::from(default_duration)));
    }

    let mut total = 0u64;
    for i in 0..sample_count as usize {
        let offset = field + i * row_stride;
        total = total.saturating_add(u64::from(read_u32(body, offset)?));
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::make_box;

    fn fullbox(version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + payload.len());
        out.extend_from_slice(&((u32::from(version) << 24) | (flags & 0x00ff_ffff)).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn make_init(tracks: &[(u32, &[u8; 4], u32, u32)]) -> Bytes {
        let mut moov = Vec::new();
        let mut mvex = Vec::new();
        for &(id, handler, timescale, default_dur) in tracks {
            let mut tkhd = vec![0u8; 16];
            tkhd[12..16].copy_from_slice(&id.to_be_bytes());
            let mut mdhd = vec![0u8; 20];
            mdhd[12..16].copy_from_slice(&timescale.to_be_bytes());
            let mut hdlr = vec![0u8; 12];
            hdlr[8..12].copy_from_slice(handler);
            let mut mdia = make_box(b"mdhd", &mdhd);
            mdia.extend(make_box(b"hdlr", &hdlr));
            let mut trak = make_box(b"tkhd", &tkhd);
            trak.extend(make_box(b"mdia", &mdia));
            moov.extend(make_box(b"trak", &trak));

            let mut trex = vec![0u8; 24];
            trex[4..8].copy_from_slice(&id.to_be_bytes());
            trex[12..16].copy_from_slice(&default_dur.to_be_bytes());
            mvex.extend(make_box(b"trex", &trex));
        }
        moov.extend(make_box(b"mvex", &mvex));
        Bytes::from(make_box(b"moov", &moov))
    }

    fn make_moof_v1(
        track_id: u32,
        tfdt: u64,
        tfhd_default_dur: Option<u32>,
        sample_durations: Option<&[u32]>,
        sample_count: u32,
    ) -> Vec<u8> {
        let (tfhd_flags, tfhd_rest) = match tfhd_default_dur {
            Some(dur) => (
                0x000008u32,
                [track_id.to_be_bytes(), dur.to_be_bytes()].concat(),
            ),
            None => (0u32, track_id.to_be_bytes().to_vec()),
        };
        let tfhd = make_box(b"tfhd", &fullbox(0, tfhd_flags, &tfhd_rest));
        let tfdt_box = make_box(b"tfdt", &fullbox(1, 0, &tfdt.to_be_bytes()));

        let trun_box = match sample_durations {
            Some(durs) => {
                let mut payload = (durs.len() as u32).to_be_bytes().to_vec();
                for &d in durs {
                    payload.extend_from_slice(&d.to_be_bytes());
                }
                make_box(b"trun", &fullbox(0, 0x000100, &payload))
            }
            None => make_box(b"trun", &fullbox(0, 0, &sample_count.to_be_bytes())),
        };

        let mut traf = tfhd;
        traf.extend(tfdt_box);
        traf.extend(trun_box);
        // Include an unknown box inside `traf` to prove tolerant skipping.
        traf.extend(make_box(b"saiz", &[0; 12]));
        let mut moof = make_box(b"moof", &make_box(b"traf", &traf));
        moof.extend(make_box(b"mdat", &[1, 2, 3, 4]));
        moof
    }

    #[test]
    fn probes_multitrack_and_multimoof_segments() {
        // Track 1 = audio 48 kHz (trex default 1024), Track 2 = video 90 kHz (trex default 3000)
        let init = make_init(&[(1, b"soun", 48_000, 1024), (2, b"vide", 90_000, 3000)]);
        let timing = InitTiming::from_init(&init).expect("valid init");

        // Two chunked moofs for audio + one moof for video with per-sample durations.
        let mut seg = Vec::new();
        seg.extend(make_moof_v1(1, 48_000 * 10, None, None, 24));
        seg.extend(make_moof_v1(1, 48_000 * 10 + 24 * 1024, None, None, 24));
        seg.extend(make_moof_v1(
            2,
            90_000 * 10,
            None,
            Some(&[3000, 3000, 3000]),
            3,
        ));

        let probed = timing.probe_segment(&Bytes::from(seg));
        assert_eq!(
            probed.audio,
            Some(TrackTimeSpan {
                start_ns: 10_000_000_000,
                end_ns: (48_000 * 10 + 48 * 1024) as u128 * 1_000_000_000 / 48_000,
            })
        );
        assert_eq!(
            probed.video,
            Some(TrackTimeSpan {
                start_ns: 10_000_000_000,
                end_ns: 10_100_000_000,
            })
        );
    }

    #[test]
    fn tfhd_default_duration_overrides_trex_and_truncation_never_panics() {
        let init = make_init(&[(1, b"vide", 90_000, 3000)]);
        let timing = InitTiming::from_init(&init).expect("valid init");
        // Override default sample duration in tfhd to 1500 (60fps instead of 30fps).
        let seg = Bytes::from(make_moof_v1(1, 90_000, Some(1500), None, 60));
        let probed = timing.probe_segment(&seg);
        assert_eq!(
            probed.video,
            Some(TrackTimeSpan {
                start_ns: 1_000_000_000,
                end_ns: 2_000_000_000,
            })
        );

        // Truncated init and segment prefixes never panic.
        for len in 0..init.len() {
            let _ = InitTiming::from_init(&init.slice(..len));
        }
        for len in 0..seg.len() {
            let _ = timing.probe_segment(&seg.slice(..len));
        }
    }
}
