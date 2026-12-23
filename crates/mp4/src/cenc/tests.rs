use std::collections::HashMap;

use bytes::Bytes;

use crate::FourCc;
use crate::box_utils::{box_at, top_level_boxes};
use crate::isobmff::parse_init_segment;
use crate::merge::{FragmentWriter, merge_init, validate_init};
use crate::test_support::{make_box, make_full_box};

use super::cipher::{Subsample, decrypt_sample_in_place, encrypt_sample_in_place, normalize_iv};
use super::{
    CencError, ContentKey, KeyId, ProtectionScheme, decrypt_init, decrypt_media_segment,
    format_kid, inspect_init, inspect_media_segment, parse_pssh_box,
};

macro_rules! fixture {
    ($name:literal) => {
        Bytes::from_static(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/dash/",
            $name
        )))
    };
}

const KID_VIDEO: KeyId = [
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
];
const KEY_VIDEO: ContentKey = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];
const KID_AUDIO: KeyId = [
    0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f,
];
const KEY_AUDIO: ContentKey = [
    0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54, 0x32, 0x10, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef,
];
const KID_ROTATED: KeyId = [
    0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f,
];
const KEY_ROTATED: ContentKey = [
    0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99,
];
const WIDEVINE_SYSTEM_ID: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];

fn make_tenc(
    version: u8,
    crypt: u8,
    skip: u8,
    is_protected: u8,
    iv_size: u8,
    kid: &KeyId,
    constant_iv: Option<&[u8]>,
) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.push(0); // reserved
    payload.push(if version >= 1 {
        (crypt << 4) | (skip & 0x0F)
    } else {
        0
    });
    payload.push(is_protected);
    payload.push(iv_size);
    payload.extend_from_slice(kid);
    if is_protected == 1 && iv_size == 0 {
        let civ = constant_iv.expect("constant IV required");
        payload.push(civ.len() as u8);
        payload.extend_from_slice(civ);
    }
    make_full_box(b"tenc", version, 0, &payload)
}

fn make_sinf(original_format: &[u8; 4], scheme: &[u8; 4], tenc: &[u8]) -> Vec<u8> {
    let frma = make_box(b"frma", original_format);
    let mut schm_payload = Vec::new();
    schm_payload.extend_from_slice(scheme);
    schm_payload.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    let schm = make_full_box(b"schm", 0, 0, &schm_payload);
    let schi = make_box(b"schi", tenc);
    let mut body = Vec::new();
    body.extend_from_slice(&frma);
    body.extend_from_slice(&schm);
    body.extend_from_slice(&schi);
    make_box(b"sinf", &body)
}

fn make_pssh(version: u8, system_id: &[u8; 16], kids: &[KeyId], data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(system_id);
    if version == 1 {
        payload.extend_from_slice(&(kids.len() as u32).to_be_bytes());
        for kid in kids {
            payload.extend_from_slice(kid);
        }
    }
    payload.extend_from_slice(&(data.len() as u32).to_be_bytes());
    payload.extend_from_slice(data);
    make_full_box(b"pssh", version, 0, &payload)
}

fn make_seig_entry(
    crypt: u8,
    skip: u8,
    is_protected: u8,
    iv_size: u8,
    kid: &KeyId,
    constant_iv: Option<&[u8]>,
) -> Vec<u8> {
    let mut out = vec![0, (crypt << 4) | (skip & 0x0F), is_protected, iv_size];
    out.extend_from_slice(kid);
    if is_protected == 1 && iv_size == 0 {
        let civ = constant_iv.expect("constant IV required");
        out.push(civ.len() as u8);
        out.extend_from_slice(civ);
    }
    out
}

fn make_sgpd_seig(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"seig");
    payload.extend_from_slice(&0u32.to_be_bytes()); // default_length = 0 (variable)
    payload.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in entries {
        payload.extend_from_slice(&(entry.len() as u32).to_be_bytes());
        payload.extend_from_slice(entry);
    }
    make_full_box(b"sgpd", 1, 0, &payload)
}

fn make_sbgp_seig(runs: &[(u32, u32)]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"seig");
    payload.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for &(count, idx) in runs {
        payload.extend_from_slice(&count.to_be_bytes());
        payload.extend_from_slice(&idx.to_be_bytes());
    }
    make_full_box(b"sbgp", 0, 0, &payload)
}

/// Transform a real clear single-track init segment fixture into a CENC-encrypted
/// init segment by wrapping its `stsd` sample entry with `encv`/`enca` + `sinf`
/// and inserting a `pssh` box into `moov`.
#[allow(clippy::too_many_arguments)]
fn encrypt_fixture_init(
    clear_init: &Bytes,
    is_video: bool,
    scheme: ProtectionScheme,
    crypt: u8,
    skip: u8,
    iv_size: u8,
    kid: &KeyId,
    constant_iv: Option<&[u8]>,
    extra_clear_entry: bool,
) -> Bytes {
    let enc_fourcc = if is_video { *b"encv" } else { *b"enca" };
    let tenc_ver = if matches!(scheme, ProtectionScheme::Cens | ProtectionScheme::Cbcs) {
        1
    } else {
        0
    };
    let tenc = make_tenc(tenc_ver, crypt, skip, 1, iv_size, kid, constant_iv);
    let pssh = make_pssh(1, &WIDEVINE_SYSTEM_ID, &[*kid], b"pssh-init-payload");

    #[allow(clippy::too_many_arguments)]
    fn rewrite_box(
        data: &Bytes,
        start: usize,
        end: usize,
        enc_fourcc: [u8; 4],
        scheme: ProtectionScheme,
        tenc: &[u8],
        pssh: &[u8],
        extra_clear_entry: bool,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut off = start;
        while off < end {
            let v = box_at(data, off, end).unwrap();
            match &v.fourcc {
                b"moov" => {
                    let mut body = rewrite_box(
                        data,
                        v.body_start,
                        v.body_end,
                        enc_fourcc,
                        scheme,
                        tenc,
                        pssh,
                        extra_clear_entry,
                    );
                    body.extend_from_slice(pssh);
                    out.extend_from_slice(&make_box(b"moov", &body));
                }
                b"trak" | b"mdia" | b"minf" | b"stbl" => {
                    let body = rewrite_box(
                        data,
                        v.body_start,
                        v.body_end,
                        enc_fourcc,
                        scheme,
                        tenc,
                        pssh,
                        extra_clear_entry,
                    );
                    out.extend_from_slice(&make_box(&v.fourcc, &body));
                }
                b"stsd" => {
                    let orig_entry = box_at(data, v.body_start + 8, v.body_end).unwrap();
                    let sinf = make_sinf(&orig_entry.fourcc, &scheme.fourcc().0, tenc);
                    let mut enc_body = data[orig_entry.body_start..orig_entry.body_end].to_vec();
                    enc_body.extend_from_slice(&sinf);
                    let enc_entry = make_box(&enc_fourcc, &enc_body);

                    let mut stsd_payload = Vec::new();
                    if extra_clear_entry {
                        stsd_payload.extend_from_slice(&2u32.to_be_bytes());
                        stsd_payload.extend_from_slice(&data[orig_entry.start..orig_entry.end]);
                        stsd_payload.extend_from_slice(&enc_entry);
                    } else {
                        stsd_payload.extend_from_slice(&1u32.to_be_bytes());
                        stsd_payload.extend_from_slice(&enc_entry);
                    }
                    out.extend_from_slice(&make_full_box(b"stsd", 0, 0, &stsd_payload));
                }
                _ => out.extend_from_slice(&data[v.start..v.end]),
            }
            off = v.end;
        }
        out
    }

    Bytes::from(rewrite_box(
        clear_init,
        0,
        clear_init.len(),
        enc_fourcc,
        scheme,
        &tenc,
        &pssh,
        extra_clear_entry,
    ))
}

#[derive(Clone, Copy)]
enum AuxMode {
    SencOnly,
    SencWithSaizSaio,
    SaizSaioInMdat,
    ConstantIvNoSenc,
    PiffUuid { override_tenc: bool },
}

/// Encrypt a real clear single-track media segment fixture with the given CENC
/// parameters and auxiliary-info container style.
#[allow(clippy::too_many_arguments)]
fn encrypt_fixture_media(
    clear_init: &Bytes,
    clear_media: &Bytes,
    scheme: ProtectionScheme,
    key: &ContentKey,
    crypt: u8,
    skip: u8,
    iv_size: u8,
    constant_iv: Option<&[u8]>,
    use_subsamples: bool,
    aux_mode: AuxMode,
    extra_traf_boxes: &[Vec<u8>],
    clear_first_sample: bool,
    override_sdi: Option<u32>,
) -> Bytes {
    // Parse sample sizes from the real clear fixture using mp4::merge.
    let merged = merge_init(std::slice::from_ref(clear_init)).unwrap();
    let default_size = merged.tracks()[0].default_sample_size;

    let mut out = Vec::new();
    let top: Vec<_> = top_level_boxes(clear_media)
        .collect::<Result<_, _>>()
        .unwrap();
    let mut i = 0;
    while i < top.len() {
        let item = &top[i];
        if item.fourcc != *b"moof" {
            out.extend_from_slice(&clear_media[item.start..item.end]);
            i += 1;
            continue;
        }
        let mdat = &top[i + 1];
        assert_eq!(mdat.fourcc, *b"mdat");

        let mut mdat_buf = clear_media[mdat.body_start..mdat.body_end].to_vec();
        // Extract tfhd & trun from the single traf.
        let moof_children: Vec<_> = {
            let mut v = Vec::new();
            let mut off = item.body_start;
            while off < item.body_end {
                let b = box_at(clear_media, off, item.body_end).unwrap();
                v.push(b);
                off = b.end;
            }
            v
        };
        let traf = moof_children.iter().find(|b| b.fourcc == *b"traf").unwrap();
        let traf_children: Vec<_> = {
            let mut v = Vec::new();
            let mut off = traf.body_start;
            while off < traf.body_end {
                let b = box_at(clear_media, off, traf.body_end).unwrap();
                v.push(b);
                off = b.end;
            }
            v
        };

        // Read sample sizes from trun(s).
        let mut sample_ranges = Vec::new();
        let mut cur = 0usize;
        let mut tfhd_default_size = None;
        for tc in &traf_children {
            if tc.fourcc == *b"tfhd" {
                let b = &clear_media[tc.body_start..tc.body_end];
                let flags = u32::from_be_bytes([0, b[1], b[2], b[3]]);
                let mut p = 8;
                if flags & 0x01 != 0 {
                    p += 8;
                }
                if flags & 0x02 != 0 {
                    p += 4;
                }
                if flags & 0x08 != 0 {
                    p += 4;
                }
                if flags & 0x10 != 0 {
                    tfhd_default_size =
                        Some(u32::from_be_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]));
                }
            }
            if tc.fourcc == *b"trun" {
                let b = &clear_media[tc.body_start..tc.body_end];
                let flags = u32::from_be_bytes([0, b[1], b[2], b[3]]);
                let count = u32::from_be_bytes([b[4], b[5], b[6], b[7]]) as usize;
                let mut p = 8;
                if flags & 0x01 != 0 {
                    p += 4;
                }
                if flags & 0x04 != 0 {
                    p += 4;
                }
                let has_dur = flags & 0x100 != 0;
                let has_sz = flags & 0x200 != 0;
                let has_fl = flags & 0x400 != 0;
                let has_cto = flags & 0x800 != 0;
                let row = 4
                    * (usize::from(has_dur)
                        + usize::from(has_sz)
                        + usize::from(has_fl)
                        + usize::from(has_cto));
                let sz_off = 4 * usize::from(has_dur);
                for r in 0..count {
                    let sz = if has_sz {
                        let s = &b[p + r * row + sz_off..p + r * row + sz_off + 4];
                        u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize
                    } else {
                        tfhd_default_size.unwrap_or(default_size) as usize
                    };
                    sample_ranges.push((cur, cur + sz));
                    cur += sz;
                }
            }
        }

        // Encrypt samples in mdat_buf and build auxiliary entries.
        let mut aux_blob = Vec::new();
        let mut saiz_sizes = Vec::new();
        for (s_idx, &(start, end)) in sample_ranges.iter().enumerate() {
            if clear_first_sample && s_idx == 0 {
                saiz_sizes.push(0u8);
                continue;
            }
            let sample = &mut mdat_buf[start..end];
            let mut iv_bytes = Vec::new();
            let iv16 = if iv_size > 0 {
                for b in 0..iv_size {
                    iv_bytes.push((s_idx as u8).wrapping_add(b).wrapping_add(1));
                }
                normalize_iv(&iv_bytes).unwrap()
            } else {
                normalize_iv(constant_iv.unwrap()).unwrap()
            };

            let subsamples = if use_subsamples && sample.len() >= 10 {
                let clear1 = 4usize;
                let rem = sample.len() - clear1;
                if rem >= 40 {
                    let prot1 = 21usize; // intentionally non-multiple of 16 for cenc test
                    let clear2 = 3usize;
                    let prot2 = rem - prot1 - clear2;
                    Some(vec![
                        Subsample {
                            clear: clear1,
                            protected: prot1,
                        },
                        Subsample {
                            clear: clear2,
                            protected: prot2,
                        },
                    ])
                } else {
                    Some(vec![Subsample {
                        clear: clear1,
                        protected: rem,
                    }])
                }
            } else {
                None
            };

            encrypt_sample_in_place(
                scheme,
                key,
                iv16,
                crypt,
                skip,
                subsamples.as_deref(),
                sample,
            );

            let entry_start = aux_blob.len();
            aux_blob.extend_from_slice(&iv_bytes);
            if use_subsamples {
                let subs = subsamples.as_deref().unwrap_or(&[]);
                aux_blob.extend_from_slice(&(subs.len() as u16).to_be_bytes());
                for sub in subs {
                    aux_blob.extend_from_slice(&(sub.clear as u16).to_be_bytes());
                    aux_blob.extend_from_slice(&(sub.protected as u32).to_be_bytes());
                }
            }
            saiz_sizes.push((aux_blob.len() - entry_start) as u8);
        }

        // If aux data lives in mdat, append it after the sample bytes.
        let mdat_aux_offset = if matches!(aux_mode, AuxMode::SaizSaioInMdat) {
            let off = mdat_buf.len();
            mdat_buf.extend_from_slice(&aux_blob);
            Some(off)
        } else {
            None
        };

        // Build extra CENC boxes for `traf`.
        let mut cenc_boxes = Vec::new();
        for b in extra_traf_boxes {
            cenc_boxes.extend_from_slice(b);
        }

        let mut saio_patch_placeholder = None;
        match aux_mode {
            AuxMode::SencOnly => {
                let flags = if use_subsamples { 0x02 } else { 0x00 };
                let mut body = (sample_ranges.len() as u32).to_be_bytes().to_vec();
                body.extend_from_slice(&aux_blob);
                cenc_boxes.extend_from_slice(&make_full_box(b"senc", 0, flags, &body));
            }
            AuxMode::SencWithSaizSaio => {
                let mut saiz_body = vec![0u8]; // default_sample_info_size = 0
                saiz_body.extend_from_slice(&(saiz_sizes.len() as u32).to_be_bytes());
                saiz_body.extend_from_slice(&saiz_sizes);
                cenc_boxes.extend_from_slice(&make_full_box(b"saiz", 0, 0, &saiz_body));

                let mut saio_body = 1u32.to_be_bytes().to_vec();
                saio_body.extend_from_slice(&0u32.to_be_bytes()); // placeholder
                cenc_boxes.extend_from_slice(&make_full_box(b"saio", 0, 0, &saio_body));

                let flags = if use_subsamples { 0x02 } else { 0x00 };
                let mut senc_body = (sample_ranges.len() as u32).to_be_bytes().to_vec();
                senc_body.extend_from_slice(&aux_blob);
                cenc_boxes.extend_from_slice(&make_full_box(b"senc", 0, flags, &senc_body));
            }
            AuxMode::SaizSaioInMdat => {
                let mut saiz_body = vec![0u8];
                saiz_body.extend_from_slice(&(saiz_sizes.len() as u32).to_be_bytes());
                saiz_body.extend_from_slice(&saiz_sizes);
                cenc_boxes.extend_from_slice(&make_full_box(b"saiz", 0, 0, &saiz_body));

                saio_patch_placeholder = Some(cenc_boxes.len());
                let mut saio_body = 1u32.to_be_bytes().to_vec();
                saio_body.extend_from_slice(&0u32.to_be_bytes()); // patched below
                cenc_boxes.extend_from_slice(&make_full_box(b"saio", 0, 0, &saio_body));
            }
            AuxMode::ConstantIvNoSenc => {}
            AuxMode::PiffUuid { override_tenc } => {
                let mut flags = if use_subsamples { 0x02u32 } else { 0x00u32 };
                let mut payload = Vec::new();
                if override_tenc {
                    flags |= 0x01;
                    payload.extend_from_slice(&[0x00, 0x00, 0x01]); // alg_id = AES-CTR
                    payload.push(iv_size);
                    payload.extend_from_slice(&KID_ROTATED);
                }
                payload.extend_from_slice(&(sample_ranges.len() as u32).to_be_bytes());
                payload.extend_from_slice(&aux_blob);

                let mut uuid_box = Vec::new();
                let total = 8 + 16 + 4 + payload.len();
                uuid_box.extend_from_slice(&(total as u32).to_be_bytes());
                uuid_box.extend_from_slice(b"uuid");
                uuid_box.extend_from_slice(&[
                    0xa2, 0x39, 0x4f, 0x52, 0x5a, 0x9b, 0x4f, 0x14, 0xa2, 0x44, 0x6c, 0x42, 0x7c,
                    0x64, 0x8d, 0xf4,
                ]);
                uuid_box.extend_from_slice(&flags.to_be_bytes());
                uuid_box.extend_from_slice(&payload);
                cenc_boxes.extend_from_slice(&uuid_box);
            }
        }

        // Rebuild traf (optionally injecting sample_description_index into tfhd).
        let mut traf_body = Vec::new();
        let mut trun_data_offset_positions = Vec::new();
        for tc in &traf_children {
            if tc.fourcc == *b"tfhd"
                && let Some(sdi) = override_sdi
            {
                let b = &clear_media[tc.body_start..tc.body_end];
                let flags = u32::from_be_bytes([0, b[1], b[2], b[3]]) | 0x02;
                let mut new_payload = Vec::new();
                new_payload.extend_from_slice(&b[4..8]); // track_id
                let mut p = 8;
                if flags & 0x01 != 0 {
                    new_payload.extend_from_slice(&b[p..p + 8]);
                    p += 8;
                }
                new_payload.extend_from_slice(&sdi.to_be_bytes());
                if u32::from_be_bytes([0, b[1], b[2], b[3]]) & 0x02 != 0 {
                    p += 4;
                }
                new_payload.extend_from_slice(&b[p..]);
                traf_body.extend_from_slice(&make_full_box(b"tfhd", b[0], flags, &new_payload));
            } else if tc.fourcc == *b"trun" {
                let start_in_traf = traf_body.len();
                traf_body.extend_from_slice(&clear_media[tc.start..tc.end]);
                let flags = u32::from_be_bytes([
                    0,
                    clear_media[tc.body_start + 1],
                    clear_media[tc.body_start + 2],
                    clear_media[tc.body_start + 3],
                ]);
                if flags & 0x01 != 0 {
                    trun_data_offset_positions.push(start_in_traf + tc.header_size + 8);
                }
            } else {
                traf_body.extend_from_slice(&clear_media[tc.start..tc.end]);
            }
        }
        let cenc_start_in_traf = traf_body.len();
        traf_body.extend_from_slice(&cenc_boxes);

        let traf_box = make_box(b"traf", &traf_body);
        let mut moof_body = Vec::new();
        let mut traf_start_in_moof_body = 0usize;
        for mc in &moof_children {
            if mc.fourcc == *b"traf" {
                traf_start_in_moof_body = moof_body.len();
                moof_body.extend_from_slice(&traf_box);
            } else {
                moof_body.extend_from_slice(&clear_media[mc.start..mc.end]);
            }
        }
        let mut moof_box = make_box(b"moof", &moof_body);
        let new_moof_len = moof_box.len();
        let new_data_offset = (new_moof_len + 8) as i32;

        // Patch trun data_offset (single trun starts at offset 0 of mdat body).
        for pos_in_traf in trun_data_offset_positions {
            let pos = 8 + traf_start_in_moof_body + 8 + pos_in_traf;
            moof_box[pos..pos + 4].copy_from_slice(&new_data_offset.to_be_bytes());
        }

        // Patch saio offset when aux data lives in mdat.
        if let (Some(saio_rel), Some(aux_off)) = (saio_patch_placeholder, mdat_aux_offset) {
            let saio_val = (new_moof_len + 8 + aux_off) as u32;
            let pos = 8 + traf_start_in_moof_body + 8 + cenc_start_in_traf + saio_rel + 16;
            moof_box[pos..pos + 4].copy_from_slice(&saio_val.to_be_bytes());
        }

        out.extend_from_slice(&moof_box);
        out.extend_from_slice(&make_box(b"mdat", &mdat_buf));
        i += 2;
    }

    Bytes::from(out)
}

#[test]
fn cipher_roundtrip_all_schemes_and_ctr_64bit_counter_wrap() {
    use aes::Aes128;
    use aes::cipher::{BlockCipherEncrypt, KeyInit};

    let key = KEY_VIDEO;
    let aes = Aes128::new_from_slice(&key).unwrap();
    let encrypt_block = |block: [u8; 16]| -> [u8; 16] {
        let mut out = block.into();
        aes.encrypt_block(&mut out);
        out.into()
    };

    // Independent AES-128 block assertions (not self-inverse roundtrips):
    // 1. ISO/IEC 23001-7 §9.2: 64-bit low counter wraps in bytes 8..16 while
    //    upper 64 bits (bytes 0..8) stay unchanged.
    let upper: [u8; 8] = [0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44];
    let iv_with_low = |low: u64| -> [u8; 16] {
        let mut iv = [0u8; 16];
        iv[..8].copy_from_slice(&upper);
        iv[8..16].copy_from_slice(&low.to_be_bytes());
        iv
    };
    let wrap_iv = iv_with_low(u64::MAX - 1);
    let mut cenc_wrap = vec![0u8; 48];
    decrypt_sample_in_place(
        ProtectionScheme::Cenc,
        &key,
        wrap_iv,
        0,
        0,
        None,
        &mut cenc_wrap,
    );
    let expected_ks0 = encrypt_block(iv_with_low(u64::MAX - 1));
    let expected_ks1 = encrypt_block(iv_with_low(u64::MAX));
    let expected_ks2 = encrypt_block(iv_with_low(0)); // upper 64 bits untouched!
    assert_eq!(&cenc_wrap[0..16], &expected_ks0);
    assert_eq!(&cenc_wrap[16..32], &expected_ks1);
    assert_eq!(&cenc_wrap[32..48], &expected_ks2);

    // 2. ISO/IEC 23001-7 §10.1: `cenc` keystream continues seamlessly across
    //    non-16-byte subsample boundaries.
    let mut cenc_sub = vec![0u8; 2 + 10 + 3 + 12];
    let cenc_subs = [
        Subsample {
            clear: 2,
            protected: 10,
        },
        Subsample {
            clear: 3,
            protected: 12,
        },
    ];
    decrypt_sample_in_place(
        ProtectionScheme::Cenc,
        &key,
        wrap_iv,
        0,
        0,
        Some(&cenc_subs),
        &mut cenc_sub,
    );
    assert_eq!(&cenc_sub[0..2], &[0u8; 2]);
    assert_eq!(&cenc_sub[2..12], &expected_ks0[0..10]);
    assert_eq!(&cenc_sub[12..15], &[0u8; 3]);
    assert_eq!(&cenc_sub[15..21], &expected_ks0[10..16]);
    assert_eq!(&cenc_sub[21..27], &expected_ks1[0..6]);

    // 3. ISO/IEC 23001-7 §10.3: `cens` skipped blocks do NOT advance the CTR counter.
    let mut cens_pat = vec![0u8; 64]; // 4 blocks with 1:2 pattern -> blocks 0 and 3 encrypted
    decrypt_sample_in_place(
        ProtectionScheme::Cens,
        &key,
        wrap_iv,
        1,
        2,
        None,
        &mut cens_pat,
    );
    assert_eq!(&cens_pat[0..16], &expected_ks0);
    assert_eq!(&cens_pat[16..32], &[0u8; 16]);
    assert_eq!(&cens_pat[32..48], &[0u8; 16]);
    assert_eq!(&cens_pat[48..64], &expected_ks1);

    // 4. ISO/IEC 23001-7 §10.4: `cbcs` chains CBC across skipped blocks and
    //    resets the IV at every subsample boundary.
    let p0 = [0x11u8; 16];
    let p_skip = [0x22u8; 16];
    let p1 = [0x33u8; 16];
    let p2 = [0x44u8; 16];
    let xor16 = |a: [u8; 16], b: [u8; 16]| -> [u8; 16] { std::array::from_fn(|i| a[i] ^ b[i]) };
    let c0 = encrypt_block(xor16(p0, wrap_iv));
    let c1 = encrypt_block(xor16(p1, c0)); // chained from c0 across skipped block!
    let c2 = encrypt_block(xor16(p2, wrap_iv)); // IV reset on subsample 1!
    let mut cbcs_sub = [c0, p_skip, c1, c2].concat();
    let cbcs_subs = [
        Subsample {
            clear: 0,
            protected: 48,
        },
        Subsample {
            clear: 0,
            protected: 16,
        },
    ];
    decrypt_sample_in_place(
        ProtectionScheme::Cbcs,
        &key,
        wrap_iv,
        1,
        1,
        Some(&cbcs_subs),
        &mut cbcs_sub,
    );
    assert_eq!(&cbcs_sub[0..16], &p0);
    assert_eq!(&cbcs_sub[16..32], &p_skip);
    assert_eq!(&cbcs_sub[32..48], &p1);
    assert_eq!(&cbcs_sub[48..64], &p2);

    // Full-sample and subsample roundtrips across all 4 schemes.
    let plaintext: Vec<u8> = (0..300).map(|i| ((i * 37 + 11) & 0xff) as u8).collect();
    let subsamples = vec![
        Subsample {
            clear: 5,
            protected: 37,
        },
        Subsample {
            clear: 9,
            protected: 185,
        },
        Subsample {
            clear: 4,
            protected: 60,
        },
    ];

    for (scheme, crypt, skip, iv) in [
        (ProtectionScheme::Cenc, 0, 0, wrap_iv),
        (ProtectionScheme::Cbc1, 0, 0, wrap_iv),
        (ProtectionScheme::Cens, 1, 9, wrap_iv),
        (ProtectionScheme::Cens, 0, 0, wrap_iv),
        (ProtectionScheme::Cbcs, 1, 9, wrap_iv),
        (ProtectionScheme::Cbcs, 0, 0, wrap_iv),
    ] {
        let mut buf = plaintext.clone();
        encrypt_sample_in_place(scheme, &key, iv, crypt, skip, None, &mut buf);
        assert_ne!(buf, plaintext, "{scheme} ({crypt}:{skip}) must alter data");
        decrypt_sample_in_place(scheme, &key, iv, crypt, skip, None, &mut buf);
        assert_eq!(buf, plaintext, "{scheme} ({crypt}:{skip}) full roundtrip");

        let mut sub_buf = plaintext.clone();
        encrypt_sample_in_place(
            scheme,
            &key,
            iv,
            crypt,
            skip,
            Some(&subsamples),
            &mut sub_buf,
        );
        assert_eq!(&sub_buf[..5], &plaintext[..5], "{scheme} clear range 0");
        assert_eq!(
            &sub_buf[42..51],
            &plaintext[42..51],
            "{scheme} clear range 1"
        );
        if !matches!(scheme, ProtectionScheme::Cenc)
            && !(scheme == ProtectionScheme::Cens && crypt == 0 && skip == 0)
        {
            assert_eq!(
                &sub_buf[288..300],
                &plaintext[288..300],
                "{scheme} trailing partial block must stay clear"
            );
        }
        decrypt_sample_in_place(
            scheme,
            &key,
            iv,
            crypt,
            skip,
            Some(&subsamples),
            &mut sub_buf,
        );
        assert_eq!(
            sub_buf, plaintext,
            "{scheme} ({crypt}:{skip}) subsample roundtrip"
        );
    }
}

#[test]
fn decrypt_real_dash_fixtures_all_four_schemes_and_merge() {
    let v_init_clear = fixture!("video-init.mp4");
    let v1_clear = fixture!("video-1.m4s");
    let v2_clear = fixture!("video-2.m4s");
    let a_init_clear = fixture!("audio-init.mp4");
    let a1_clear = fixture!("audio-1.m4s");

    let mut keys = HashMap::new();
    keys.insert(KID_VIDEO, KEY_VIDEO);
    keys.insert(KID_AUDIO, KEY_AUDIO);

    let const_iv = [0x5au8; 16];
    let cases = [
        (
            ProtectionScheme::Cenc,
            0,
            0,
            8,
            None,
            true,
            AuxMode::SencWithSaizSaio,
        ),
        (
            ProtectionScheme::Cbc1,
            0,
            0,
            16,
            None,
            false,
            AuxMode::SencOnly,
        ),
        (
            ProtectionScheme::Cens,
            1,
            9,
            8,
            None,
            true,
            AuxMode::SencOnly,
        ),
        (
            ProtectionScheme::Cbcs,
            1,
            9,
            0,
            Some(const_iv.as_slice()),
            true,
            AuxMode::SencOnly,
        ),
    ];

    for (scheme, crypt, skip, iv_size, civ, subs, aux_mode) in cases {
        let v_init_enc = encrypt_fixture_init(
            &v_init_clear,
            true,
            scheme,
            crypt,
            skip,
            iv_size,
            &KID_VIDEO,
            civ,
            false,
        );
        // Audio under cbcs uses constant IV with crypt=0, skip=0 and no senc box.
        let (a_crypt, a_skip, a_iv_size, a_civ, a_aux) = if scheme == ProtectionScheme::Cbcs {
            (
                0,
                0,
                0,
                Some(const_iv.as_slice()),
                AuxMode::ConstantIvNoSenc,
            )
        } else {
            (crypt, skip, iv_size, civ, aux_mode)
        };
        let a_init_enc = encrypt_fixture_init(
            &a_init_clear,
            false,
            scheme,
            a_crypt,
            a_skip,
            a_iv_size,
            &KID_AUDIO,
            a_civ,
            false,
        );

        // Decrypt inits and verify clear codec metadata + merge compatibility.
        let v_dec_init = decrypt_init(&v_init_enc).unwrap();
        let a_dec_init = decrypt_init(&a_init_enc).unwrap();
        assert!(v_dec_init.info.is_encrypted);
        assert!(a_dec_init.info.is_encrypted);
        assert_eq!(v_dec_init.info.key_ids, vec![KID_VIDEO]);
        assert_eq!(a_dec_init.info.key_ids, vec![KID_AUDIO]);
        assert_eq!(
            parse_init_segment(&v_dec_init.data).video_codec,
            Some(crate::VideoCodec::H264)
        );
        assert_eq!(
            parse_init_segment(&a_dec_init.data).audio_codec,
            Some("AAC")
        );
        assert_eq!(validate_init(&v_dec_init.data).unwrap(), 1);
        assert_eq!(validate_init(&a_dec_init.data).unwrap(), 1);

        let v1_enc = encrypt_fixture_media(
            &v_init_clear,
            &v1_clear,
            scheme,
            &KEY_VIDEO,
            crypt,
            skip,
            iv_size,
            civ,
            subs,
            aux_mode,
            &[],
            false,
            None,
        );
        let v2_enc = encrypt_fixture_media(
            &v_init_clear,
            &v2_clear,
            scheme,
            &KEY_VIDEO,
            crypt,
            skip,
            iv_size,
            civ,
            subs,
            aux_mode,
            &[],
            false,
            None,
        );
        let a1_enc = encrypt_fixture_media(
            &a_init_clear,
            &a1_clear,
            scheme,
            &KEY_AUDIO,
            a_crypt,
            a_skip,
            a_iv_size,
            a_civ,
            false,
            a_aux,
            &[],
            false,
            None,
        );

        let inspected = inspect_media_segment(&v_dec_init.info, &v1_enc).unwrap();
        assert_eq!(inspected.required_kids, vec![KID_VIDEO]);
        assert_eq!(inspected.schemes, vec![scheme]);

        let v1_dec = decrypt_media_segment(&v_dec_init.info, &v1_enc, &keys).unwrap();
        let v2_dec = decrypt_media_segment(&v_dec_init.info, &v2_enc, &keys).unwrap();
        let a1_dec = decrypt_media_segment(&a_dec_init.info, &a1_enc, &keys).unwrap();

        // Merge the decrypted video and audio tracks and compare sample data against clear originals.
        let clear_merged = merge_init(&[v_init_clear.clone(), a_init_clear.clone()]).unwrap();
        let dec_merged = merge_init(&[v_dec_init.data.clone(), a_dec_init.data.clone()]).unwrap();

        let clear_v1_frags = clear_merged.parse_media_segment(0, &v1_clear, 0).unwrap();
        let dec_v1_frags = dec_merged.parse_media_segment(0, &v1_dec, 0).unwrap();
        let clear_v2_frags = clear_merged.parse_media_segment(0, &v2_clear, 0).unwrap();
        let dec_v2_frags = dec_merged.parse_media_segment(0, &v2_dec, 0).unwrap();
        let clear_a1_frags = clear_merged.parse_media_segment(1, &a1_clear, 0).unwrap();
        let dec_a1_frags = dec_merged.parse_media_segment(1, &a1_dec, 0).unwrap();

        let mut clear_bytes = Vec::new();
        let mut clear_writer = FragmentWriter::new();
        for f in clear_v1_frags
            .into_iter()
            .chain(clear_a1_frags)
            .chain(clear_v2_frags)
        {
            clear_writer.write(f, &mut clear_bytes).unwrap();
        }
        let mut dec_bytes = Vec::new();
        let mut dec_writer = FragmentWriter::new();
        for f in dec_v1_frags
            .into_iter()
            .chain(dec_a1_frags)
            .chain(dec_v2_frags)
        {
            dec_writer.write(f, &mut dec_bytes).unwrap();
        }
        assert_eq!(
            dec_bytes, clear_bytes,
            "decrypted merged stream must match clear original byte-for-byte for {scheme}"
        );
    }
}

#[test]
fn decrypt_saiz_saio_without_senc_and_piff_uuid_override() {
    let v_init_clear = fixture!("video-init.mp4");
    let v1_clear = fixture!("video-1.m4s");

    let v_init_enc = encrypt_fixture_init(
        &v_init_clear,
        true,
        ProtectionScheme::Cenc,
        0,
        0,
        8,
        &KID_VIDEO,
        None,
        false,
    );
    let dec_init = decrypt_init(&v_init_enc).unwrap();

    // Case 1: saiz + saio pointing into mdat, no senc box.
    let v1_saio = encrypt_fixture_media(
        &v_init_clear,
        &v1_clear,
        ProtectionScheme::Cenc,
        &KEY_VIDEO,
        0,
        0,
        8,
        None,
        true,
        AuxMode::SaizSaioInMdat,
        &[],
        false,
        None,
    );
    let mut keys = HashMap::new();
    keys.insert(KID_VIDEO, KEY_VIDEO);
    let dec_saio = decrypt_media_segment(&dec_init.info, &v1_saio, &keys).unwrap();
    let clear_merged = merge_init(std::slice::from_ref(&v_init_clear)).unwrap();
    let dec_merged = merge_init(std::slice::from_ref(&dec_init.data)).unwrap();
    let orig_frags = clear_merged.parse_media_segment(0, &v1_clear, 0).unwrap();
    let dec_frags = dec_merged.parse_media_segment(0, &dec_saio, 0).unwrap();
    assert_eq!(orig_frags.len(), dec_frags.len());
    // Sample bytes match even though trailing aux bytes stayed inside mdat beyond last sample.
    let mut clear_out = Vec::new();
    let mut dec_out = Vec::new();
    FragmentWriter::new()
        .write(orig_frags[0].clone(), &mut clear_out)
        .unwrap();
    FragmentWriter::new()
        .write(dec_frags[0].clone(), &mut dec_out)
        .unwrap();
    assert_eq!(dec_frags[0].sample_count(), orig_frags[0].sample_count());
    let sample_len = orig_frags[0].media_data_len();
    assert!(dec_out.len() >= clear_out.len());
    // Extract mdat payloads from the clear and decrypted outputs to verify exact sample bytes.
    let mdat_of = |b: &Bytes| {
        top_level_boxes(b)
            .map(Result::unwrap)
            .find(|v| v.fourcc == *b"mdat")
            .map(|v| b.slice(v.body_start..v.body_end))
            .unwrap()
    };
    assert_eq!(
        &mdat_of(&Bytes::from(dec_out))[..sample_len],
        &mdat_of(&Bytes::from(clear_out.clone()))[..sample_len]
    );

    // Case 2: PIFF uuid sample encryption box with OverrideTrackEncryptionBox -> KID_ROTATED.
    let v1_piff = encrypt_fixture_media(
        &v_init_clear,
        &v1_clear,
        ProtectionScheme::Cenc,
        &KEY_ROTATED,
        0,
        0,
        8,
        None,
        true,
        AuxMode::PiffUuid {
            override_tenc: true,
        },
        &[],
        false,
        None,
    );
    let info = inspect_media_segment(&dec_init.info, &v1_piff).unwrap();
    assert_eq!(info.required_kids, vec![KID_ROTATED]);
    keys.insert(KID_ROTATED, KEY_ROTATED);
    let dec_piff = decrypt_media_segment(&dec_init.info, &v1_piff, &keys).unwrap();
    let piff_frags = dec_merged.parse_media_segment(0, &dec_piff, 0).unwrap();
    let mut piff_out = Vec::new();
    FragmentWriter::new()
        .write(piff_frags[0].clone(), &mut piff_out)
        .unwrap();
    assert_eq!(piff_out, clear_out);
}

#[test]
fn decrypt_clear_lead_seig_and_key_rotation() {
    let v_init_clear = fixture!("video-init.mp4");
    let v1_clear = fixture!("video-1.m4s");

    let v_init_enc = encrypt_fixture_init(
        &v_init_clear,
        true,
        ProtectionScheme::Cenc,
        0,
        0,
        8,
        &KID_VIDEO,
        None,
        false,
    );
    let dec_init = decrypt_init(&v_init_enc).unwrap();

    // Fragment-level seig: sample 0 is clear (isProtected = 0), remaining samples use KID_ROTATED.
    let sgpd = make_sgpd_seig(&[
        make_seig_entry(0, 0, 0, 0, &[0u8; 16], None),
        make_seig_entry(0, 0, 1, 8, &KID_ROTATED, None),
    ]);
    // 0x10001 = fragment entry 1 (clear); 0x10002 = fragment entry 2 (KID_ROTATED).
    let sbgp = make_sbgp_seig(&[(1, 0x1_0001), (1000, 0x1_0002)]);

    let v1_enc = encrypt_fixture_media(
        &v_init_clear,
        &v1_clear,
        ProtectionScheme::Cenc,
        &KEY_ROTATED,
        0,
        0,
        8,
        None,
        true,
        AuxMode::SencWithSaizSaio,
        &[sgpd, sbgp],
        true,
        None,
    );

    // Inspection must report ONLY KID_ROTATED (not KID_VIDEO from tenc!).
    let inspected = inspect_media_segment(&dec_init.info, &v1_enc).unwrap();
    assert_eq!(inspected.required_kids, vec![KID_ROTATED]);

    // Decrypting with ONLY KID_ROTATED succeeds even without KID_VIDEO!
    let mut keys = HashMap::new();
    keys.insert(KID_ROTATED, KEY_ROTATED);
    let v1_dec = decrypt_media_segment(&dec_init.info, &v1_enc, &keys).unwrap();

    let clear_merged = merge_init(std::slice::from_ref(&v_init_clear)).unwrap();
    let dec_merged = merge_init(std::slice::from_ref(&dec_init.data)).unwrap();
    let mut orig_out = Vec::new();
    let mut dec_out = Vec::new();
    FragmentWriter::new()
        .write(
            clear_merged.parse_media_segment(0, &v1_clear, 0).unwrap()[0].clone(),
            &mut orig_out,
        )
        .unwrap();
    FragmentWriter::new()
        .write(
            dec_merged.parse_media_segment(0, &v1_dec, 0).unwrap()[0].clone(),
            &mut dec_out,
        )
        .unwrap();
    assert_eq!(dec_out, orig_out);
}

#[test]
fn decrypt_dual_stsd_clear_lead_entry_passes_through_clear() {
    let v_init_clear = fixture!("video-init.mp4");
    let v1_clear = fixture!("video-1.m4s");

    // stsd entry 1 = clear avc1, stsd entry 2 = encrypted encv.
    let v_init_dual = encrypt_fixture_init(
        &v_init_clear,
        true,
        ProtectionScheme::Cenc,
        0,
        0,
        8,
        &KID_VIDEO,
        None,
        true,
    );
    let dec_init = decrypt_init(&v_init_dual).unwrap();
    assert!(dec_init.info.is_encrypted);
    assert_eq!(dec_init.info.tracks[0].sample_entries.len(), 2);
    assert!(dec_init.info.tracks[0].sample_entries[0].is_none());
    assert!(dec_init.info.tracks[0].sample_entries[1].is_some());

    // Segment referencing sample_description_index = 1 (clear) needs NO keys.
    let empty_keys: HashMap<KeyId, ContentKey> = HashMap::new();
    let inspected = inspect_media_segment(&dec_init.info, &v1_clear).unwrap();
    assert!(inspected.required_kids.is_empty());
    let dec = decrypt_media_segment(&dec_init.info, &v1_clear, &empty_keys).unwrap();
    assert_eq!(dec, v1_clear);

    // Segment referencing sample_description_index = 2 (encrypted) decrypts with KID_VIDEO.
    let v1_enc = encrypt_fixture_media(
        &v_init_clear,
        &v1_clear,
        ProtectionScheme::Cenc,
        &KEY_VIDEO,
        0,
        0,
        8,
        None,
        true,
        AuxMode::SencOnly,
        &[],
        false,
        Some(2),
    );
    let inspected_enc = inspect_media_segment(&dec_init.info, &v1_enc).unwrap();
    assert_eq!(inspected_enc.required_kids, vec![KID_VIDEO]);
    let err = decrypt_media_segment(&dec_init.info, &v1_enc, &empty_keys).unwrap_err();
    assert_eq!(err, CencError::MissingKey { kid: KID_VIDEO });
    assert!(err.to_string().contains(&format_kid(&KID_VIDEO)));
}

#[test]
fn clear_segments_are_zero_copy_and_pssh_parses() {
    let clear_init = fixture!("video-init.mp4");
    let dec = decrypt_init(&clear_init).unwrap();
    assert!(!dec.info.is_encrypted);
    assert_eq!(dec.data.as_ptr(), clear_init.as_ptr());

    let pssh_v1 = Bytes::from(make_pssh(
        1,
        &WIDEVINE_SYSTEM_ID,
        &[KID_VIDEO, KID_AUDIO],
        b"init-data",
    ));
    let parsed = parse_pssh_box(&pssh_v1).unwrap();
    assert_eq!(parsed.version, 1);
    assert_eq!(parsed.system_id, WIDEVINE_SYSTEM_ID);
    assert_eq!(parsed.key_ids, vec![KID_VIDEO, KID_AUDIO]);
    assert_eq!(parsed.data.as_ref(), b"init-data");
}

#[test]
fn unsupported_scheme_and_legacy_protection_are_rejected() {
    let tenc = make_tenc(0, 0, 0, 1, 8, &KID_VIDEO, None);
    let bad_sinf = make_sinf(b"avc1", b"xxxx", &tenc);
    let mut enc_entry = vec![0u8; 78];
    enc_entry.extend_from_slice(&bad_sinf);
    let stsd_body = {
        let mut p = 1u32.to_be_bytes().to_vec();
        p.extend_from_slice(&make_box(b"encv", &enc_entry));
        p
    };
    let bad_init = Bytes::from(make_box(
        b"moov",
        &make_box(
            b"trak",
            &[
                make_full_box(b"tkhd", 0, 0, &[0u8; 80]),
                make_box(
                    b"mdia",
                    &make_box(
                        b"minf",
                        &make_box(b"stbl", &make_full_box(b"stsd", 0, 0, &stsd_body)),
                    ),
                ),
            ]
            .concat(),
        ),
    ));
    assert_eq!(
        inspect_init(&bad_init),
        Err(CencError::UnsupportedScheme {
            scheme: FourCc(*b"xxxx")
        })
    );

    // Legacy drms sample entry is rejected as UnsupportedProtection.
    let drms_stsd = {
        let mut p = 1u32.to_be_bytes().to_vec();
        p.extend_from_slice(&make_box(b"drms", &[0u8; 28]));
        p
    };
    let legacy_init = Bytes::from(make_box(
        b"moov",
        &make_box(
            b"trak",
            &[
                make_full_box(b"tkhd", 0, 0, &[0u8; 80]),
                make_box(
                    b"mdia",
                    &make_box(
                        b"minf",
                        &make_box(b"stbl", &make_full_box(b"stsd", 0, 0, &drms_stsd)),
                    ),
                ),
            ]
            .concat(),
        ),
    ));
    assert_eq!(
        inspect_init(&legacy_init),
        Err(CencError::UnsupportedProtection {
            fourcc: FourCc(*b"drms")
        })
    );
}

#[test]
fn malformed_inputs_never_panic() {
    let clear_init = fixture!("video-init.mp4");
    let enc_init = encrypt_fixture_init(
        &clear_init,
        true,
        ProtectionScheme::Cenc,
        0,
        0,
        8,
        &KID_VIDEO,
        None,
        false,
    );
    let dec_init = decrypt_init(&enc_init).unwrap();
    let keys: HashMap<KeyId, ContentKey> = [(KID_VIDEO, KEY_VIDEO)].into_iter().collect();

    let wrap_moov_stbl = |stbl_children: &[u8]| -> Bytes {
        let mut tkhd = vec![0u8; 80];
        tkhd[12..16].copy_from_slice(&1u32.to_be_bytes());
        Bytes::from(make_box(
            b"moov",
            &make_box(
                b"trak",
                &[
                    make_full_box(b"tkhd", 0, 0, &tkhd),
                    make_box(
                        b"mdia",
                        &make_box(b"minf", &make_box(b"stbl", stbl_children)),
                    ),
                ]
                .concat(),
            ),
        ))
    };

    let wrap_moof_mdat = |traf_extra: &[u8], mdat_body: &[u8]| -> Bytes {
        // tfhd: track_id = 1, default-base-is-moof (0x020000)
        let tfhd = make_full_box(b"tfhd", 0, 0x020000, &1u32.to_be_bytes());
        let traf = make_box(b"traf", &[tfhd, traf_extra.to_vec()].concat());
        let moof = make_box(b"moof", &traf);
        let mdat = make_box(b"mdat", mdat_body);
        Bytes::from([moof, mdat].concat())
    };

    // Hostile huge counts in pssh, sgpd, sbgp, trun, saiz, and senc must fail cleanly without OOM.
    let hostile_pssh = Bytes::from(make_full_box(
        b"pssh",
        1,
        0,
        &[
            &[0u8; 16][..],
            &u32::MAX.to_be_bytes()[..],
            &0u32.to_be_bytes()[..],
        ]
        .concat(),
    ));
    assert!(parse_pssh_box(&hostile_pssh).is_err());

    let valid_enc_stsd = {
        let tenc = make_tenc(0, 0, 0, 1, 8, &KID_VIDEO, None);
        let sinf = make_sinf(b"avc1", b"cenc", &tenc);
        let mut enc_entry = vec![0u8; 78];
        enc_entry.extend_from_slice(&sinf);
        let mut stsd_body = 1u32.to_be_bytes().to_vec();
        stsd_body.extend_from_slice(&make_box(b"encv", &enc_entry));
        make_full_box(b"stsd", 0, 0, &stsd_body)
    };

    // Truncated tenc and sinf bodies inside validly framed encv/stsd/moov.
    for broken_sinf in [
        make_sinf(b"avc1", b"cenc", &make_full_box(b"tenc", 0, 0, &[0u8; 5])),
        make_box(b"sinf", &make_box(b"frma", b"avc1")), // missing schm/schi
        make_box(b"sinf", &make_full_box(b"schm", 0, 0, &[0u8; 2])), // truncated schm
    ] {
        let mut enc_entry = vec![0u8; 78];
        enc_entry.extend_from_slice(&broken_sinf);
        let mut stsd_body = 1u32.to_be_bytes().to_vec();
        stsd_body.extend_from_slice(&make_box(b"encv", &enc_entry));
        let moov = wrap_moov_stbl(&make_full_box(b"stsd", 0, 0, &stsd_body));
        assert!(decrypt_init(&moov).is_err());
    }

    // Hostile/truncated sgpd and sbgp (`seig`) in moov.
    let hostile_sgpd = make_full_box(
        b"sgpd",
        1,
        0,
        &[
            &b"seig"[..],
            &20u32.to_be_bytes()[..],
            &u32::MAX.to_be_bytes()[..],
        ]
        .concat(),
    );
    assert!(
        decrypt_init(&wrap_moov_stbl(
            &[valid_enc_stsd, hostile_sgpd.clone()].concat()
        ))
        .is_err()
    );

    let hostile_sbgp = make_full_box(
        b"sbgp",
        0,
        0,
        &[&b"seig"[..], &u32::MAX.to_be_bytes()[..]].concat(),
    );

    // Hostile/truncated sgpd, sbgp, trun, senc, saiz, saio, and mismatched subsample sums in moof+mdat.
    let one_sample_trun = make_full_box(
        b"trun",
        0,
        0x000201, // data_offset + sample_size
        &[
            &1u32.to_be_bytes()[..],
            &0i32.to_be_bytes()[..],
            &16u32.to_be_bytes()[..],
        ]
        .concat(),
    );
    let hostile_trun = make_full_box(b"trun", 0, 0x000200, &u32::MAX.to_be_bytes());
    let hostile_senc = make_full_box(b"senc", 0, 0x02, &u32::MAX.to_be_bytes());
    let truncated_senc = make_full_box(b"senc", 0, 0, &[0, 0, 0, 1, 1, 2, 3]);
    let hostile_saiz = make_full_box(b"saiz", 0, 0, &[0, 0xff, 0xff, 0xff, 0xff]);
    let truncated_saio = make_full_box(b"saio", 0, 0, &1u32.to_be_bytes());
    let bad_subsample_senc = make_full_box(
        b"senc",
        0,
        0x02,
        &[
            &1u32.to_be_bytes()[..],
            &[0u8; 8][..],           // 8-byte IV
            &1u16.to_be_bytes()[..], // 1 subsample
            &10u16.to_be_bytes()[..],
            &99u32.to_be_bytes()[..], // 10 + 99 != 16-byte sample
        ]
        .concat(),
    );

    for traf_extra in [
        hostile_trun,
        [one_sample_trun.clone(), hostile_sgpd].concat(),
        [one_sample_trun.clone(), hostile_sbgp].concat(),
        [one_sample_trun.clone(), hostile_senc].concat(),
        [one_sample_trun.clone(), truncated_senc].concat(),
        [
            one_sample_trun.clone(),
            hostile_saiz,
            truncated_saio.clone(),
        ]
        .concat(),
        [one_sample_trun.clone(), truncated_saio].concat(),
        [one_sample_trun, bad_subsample_senc].concat(),
    ] {
        let seg = wrap_moof_mdat(&traf_extra, &[0u8; 16]);
        assert!(decrypt_media_segment(&dec_init.info, &seg, &keys).is_err());
    }
}

#[test]
fn batched_cipher_matches_independent_single_block_reference_across_batch_boundaries() {
    use aes::Aes128;
    use cipher::{BlockCipherEncrypt, KeyInit};

    let key: ContentKey = [
        0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f,
        0x3c,
    ];
    let aes = Aes128::new((&key).into());
    // Choose a counter starting near u64::MAX so the 64-block batch crosses the
    // 64-bit wrap boundary (ISO/IEC 23001-7 §9.2: wraps low 64 bits only).
    let ctr_iv: [u8; 16] = [
        0xde, 0xad, 0xbe, 0xef, 0xca, 0xfe, 0xba, 0xbe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xe0,
    ];
    let cbc_iv: [u8; 16] = [0x42; 16];

    // 1) `cenc`: 2 subsamples whose first protected slice is non-block-aligned
    //    (1379 bytes = 86 blocks + 3 bytes) and second is 1405 bytes, forcing
    //    both >64-block batches and cross-subsample partial keystream reuse.
    let subsamples_cenc = [
        Subsample {
            clear: 11,
            protected: 1379,
        },
        Subsample {
            clear: 19,
            protected: 1405,
        },
    ];
    let plain_cenc: Vec<u8> = (0usize..(11 + 1379 + 19 + 1405))
        .map(|i| (i.wrapping_mul(31).wrapping_add(7)) as u8)
        .collect();
    let mut ref_cenc = plain_cenc.clone();
    {
        let mut lo = u64::from_be_bytes(ctr_iv[8..16].try_into().unwrap());
        let mut ks = [0u8; 16];
        let mut ks_off = 16usize;
        let mut pos = 0usize;
        for sub in subsamples_cenc {
            pos += sub.clear;
            for b in &mut ref_cenc[pos..pos + sub.protected] {
                if ks_off == 16 {
                    let mut blk = [0u8; 16];
                    blk[..8].copy_from_slice(&ctr_iv[..8]);
                    blk[8..16].copy_from_slice(&lo.to_be_bytes());
                    lo = lo.wrapping_add(1);
                    let mut arr = blk.into();
                    aes.encrypt_block(&mut arr);
                    ks = arr.into();
                    ks_off = 0;
                }
                *b ^= ks[ks_off];
                ks_off += 1;
            }
            pos += sub.protected;
        }
    }
    let mut decrypted_cenc = ref_cenc;
    decrypt_sample_in_place(
        ProtectionScheme::Cenc,
        &key,
        ctr_iv,
        0,
        0,
        Some(&subsamples_cenc),
        &mut decrypted_cenc,
    );
    assert_eq!(decrypted_cenc, plain_cenc);

    // 2) `cens` 1:9 over 20,000 bytes (~125 encrypted blocks > 64-block batch)
    //    across 2 subsamples so the patterned CTR counter crosses a batch flush.
    let subsamples_pat = [
        Subsample {
            clear: 9,
            protected: 12_007,
        },
        Subsample {
            clear: 13,
            protected: 8_011,
        },
    ];
    let plain_pat: Vec<u8> = (0usize..(9 + 12_007 + 13 + 8_011))
        .map(|i| (i.wrapping_mul(17).wrapping_add(3)) as u8)
        .collect();
    let mut ref_cens = plain_pat.clone();
    {
        let mut lo = u64::from_be_bytes(ctr_iv[8..16].try_into().unwrap());
        let mut pos = 0usize;
        for sub in subsamples_pat {
            pos += sub.clear;
            let blocks = ref_cens[pos..pos + sub.protected].as_chunks_mut::<16>().0;
            for (bi, blk) in blocks.iter_mut().enumerate() {
                if bi % 10 == 0 {
                    let mut ctr = [0u8; 16];
                    ctr[..8].copy_from_slice(&ctr_iv[..8]);
                    ctr[8..16].copy_from_slice(&lo.to_be_bytes());
                    lo = lo.wrapping_add(1);
                    let mut arr = ctr.into();
                    aes.encrypt_block(&mut arr);
                    let ks: [u8; 16] = arr.into();
                    for (dst, k) in blk.iter_mut().zip(ks) {
                        *dst ^= k;
                    }
                }
            }
            pos += sub.protected;
        }
    }
    let mut decrypted_cens = ref_cens;
    decrypt_sample_in_place(
        ProtectionScheme::Cens,
        &key,
        ctr_iv,
        1,
        9,
        Some(&subsamples_pat),
        &mut decrypted_cens,
    );
    assert_eq!(decrypted_cens, plain_pat);

    // 3) `cbc1` and `cbcs` (both 1:9 patterned and 0:0 full-block) across >64
    //    encrypted blocks, encrypted by independent single-block `encrypt_sample_in_place`.
    for (scheme, crypt, skip) in [
        (ProtectionScheme::Cbc1, 0, 0),
        (ProtectionScheme::Cbcs, 0, 0),
        (ProtectionScheme::Cbcs, 1, 9),
    ] {
        let mut buf = plain_pat.clone();
        encrypt_sample_in_place(
            scheme,
            &key,
            cbc_iv,
            crypt,
            skip,
            Some(&subsamples_pat),
            &mut buf,
        );
        assert_ne!(buf, plain_pat);
        decrypt_sample_in_place(
            scheme,
            &key,
            cbc_iv,
            crypt,
            skip,
            Some(&subsamples_pat),
            &mut buf,
        );
        assert_eq!(buf, plain_pat, "mismatch for {scheme} {crypt}:{skip}");
    }
}

#[test]
fn prepared_media_segment_roundtrip_and_clear_lead_zero_copy() {
    let v_init_clear = fixture!("video-init.mp4");
    let v1_clear = fixture!("video-1.m4s");
    let v_init_dual = encrypt_fixture_init(
        &v_init_clear,
        true,
        ProtectionScheme::Cenc,
        0,
        0,
        8,
        &KID_VIDEO,
        None,
        true,
    );
    let v1_enc = encrypt_fixture_media(
        &v_init_clear,
        &v1_clear,
        ProtectionScheme::Cenc,
        &KEY_VIDEO,
        0,
        0,
        8,
        None,
        true,
        AuxMode::SencOnly,
        &[],
        false,
        Some(2),
    );
    let dec_init = decrypt_init(&v_init_dual).unwrap();

    // Clear-lead segment reports `needs_decryption() == false` and unwraps zero-copy.
    let prepared_clear = super::prepare_media_segment(&dec_init.info, v1_clear.clone()).unwrap();
    assert!(!prepared_clear.needs_decryption());
    assert!(prepared_clear.key_info().required_kids.is_empty());
    assert_eq!(prepared_clear.into_bytes(), v1_clear);

    // Encrypted segment parses once and decrypts cleanly with tuple and slice KeyLookup.
    let prepared_enc = super::PreparedMediaSegment::parse(&dec_init.info, v1_enc.clone()).unwrap();
    assert!(prepared_enc.needs_decryption());
    assert_eq!(prepared_enc.key_info().required_kids, vec![KID_VIDEO]);

    let via_prepared = prepared_enc
        .decrypt(&dec_init.info, &(KID_VIDEO, KEY_VIDEO))
        .unwrap();
    let via_oneshot =
        decrypt_media_segment(&dec_init.info, &v1_enc, &[(KID_VIDEO, KEY_VIDEO)][..]).unwrap();
    assert_eq!(via_prepared, via_oneshot);
}
