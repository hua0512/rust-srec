use std::collections::HashMap;
use std::hint::black_box;

use bytes::Bytes;
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mp4::cenc::{
    ContentKey, KeyId, PreparedMediaSegment, ProtectionScheme, decrypt_init, decrypt_media_segment,
    inspect_media_segment,
};

const KID: KeyId = [
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
];
const KEY: ContentKey = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

fn make_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let size = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(body);
    out
}

fn make_full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.push(version);
    body.push(((flags >> 16) & 0xFF) as u8);
    body.push(((flags >> 8) & 0xFF) as u8);
    body.push((flags & 0xFF) as u8);
    body.extend_from_slice(payload);
    make_box(fourcc, &body)
}

fn make_encrypted_init(
    scheme: ProtectionScheme,
    crypt: u8,
    skip: u8,
    per_sample_iv_size: u8,
    constant_iv: Option<&[u8]>,
) -> Bytes {
    let mut tkhd_payload = vec![0u8; 84];
    tkhd_payload[8..12].copy_from_slice(&1u32.to_be_bytes());
    let tkhd = make_full_box(b"tkhd", 0, 3, &tkhd_payload);

    let frma = make_box(b"frma", b"avc1");
    let mut schm_payload = Vec::with_capacity(8);
    schm_payload.extend_from_slice(&scheme.fourcc().0);
    schm_payload.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    let schm = make_full_box(b"schm", 0, 0, &schm_payload);

    let tenc_version = u8::from(crypt > 0 || skip > 0 || constant_iv.is_some());
    let mut tenc_payload = Vec::with_capacity(37);
    tenc_payload.push(0);
    tenc_payload.push((crypt << 4) | (skip & 0x0F));
    tenc_payload.push(1);
    tenc_payload.push(per_sample_iv_size);
    tenc_payload.extend_from_slice(&KID);
    if let Some(iv) = constant_iv {
        tenc_payload.push(iv.len() as u8);
        tenc_payload.extend_from_slice(iv);
    }
    let tenc = make_full_box(b"tenc", tenc_version, 0, &tenc_payload);
    let schi = make_box(b"schi", &tenc);

    let mut sinf_body = Vec::new();
    sinf_body.extend_from_slice(&frma);
    sinf_body.extend_from_slice(&schm);
    sinf_body.extend_from_slice(&schi);
    let sinf = make_box(b"sinf", &sinf_body);

    let mut encv_body = vec![0u8; 78];
    encv_body[6..8].copy_from_slice(&1u16.to_be_bytes());
    encv_body.extend_from_slice(&sinf);
    let encv = make_box(b"encv", &encv_body);

    let mut stsd_payload = Vec::new();
    stsd_payload.extend_from_slice(&1u32.to_be_bytes());
    stsd_payload.extend_from_slice(&encv);
    let stsd = make_full_box(b"stsd", 0, 0, &stsd_payload);

    let stbl = make_box(b"stbl", &stsd);
    let minf = make_box(b"minf", &stbl);
    let mdia = make_box(b"mdia", &minf);

    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd);
    trak_body.extend_from_slice(&mdia);
    let trak = make_box(b"trak", &trak_body);

    let mut trex_payload = Vec::with_capacity(20);
    trex_payload.extend_from_slice(&1u32.to_be_bytes());
    trex_payload.extend_from_slice(&1u32.to_be_bytes());
    trex_payload.extend_from_slice(&0u32.to_be_bytes());
    trex_payload.extend_from_slice(&0u32.to_be_bytes());
    trex_payload.extend_from_slice(&0u32.to_be_bytes());
    let trex = make_full_box(b"trex", 0, 0, &trex_payload);
    let mvex = make_box(b"mvex", &trex);

    let mut moov_body = Vec::new();
    moov_body.extend_from_slice(&trak);
    moov_body.extend_from_slice(&mvex);
    Bytes::from(make_box(b"moov", &moov_body))
}

fn make_encrypted_segment(
    sample_count: usize,
    sample_size: usize,
    per_sample_iv_size: u8,
    use_subsamples: bool,
) -> Bytes {
    let tfhd = make_full_box(b"tfhd", 0, 0x02_0000, &1u32.to_be_bytes());

    let mut trun_payload = Vec::with_capacity(8 + sample_count * 4);
    trun_payload.extend_from_slice(&(sample_count as u32).to_be_bytes());
    trun_payload.extend_from_slice(&0i32.to_be_bytes());
    for _ in 0..sample_count {
        trun_payload.extend_from_slice(&(sample_size as u32).to_be_bytes());
    }
    let trun_placeholder = make_full_box(b"trun", 0, 0x00_0201, &trun_payload);

    let senc = if per_sample_iv_size > 0 || use_subsamples {
        let mut senc_payload = Vec::new();
        senc_payload.extend_from_slice(&(sample_count as u32).to_be_bytes());
        for i in 0..sample_count {
            if per_sample_iv_size == 8 {
                senc_payload.extend_from_slice(&(i as u64).to_be_bytes());
            } else if per_sample_iv_size == 16 {
                senc_payload.extend_from_slice(&(i as u64).to_be_bytes());
                senc_payload.extend_from_slice(&0u64.to_be_bytes());
            }
            if use_subsamples {
                // Realistic H.264/HEVC slice: 16-byte NAL header clear + rest protected.
                let clear = 16u16;
                let protected = (sample_size - usize::from(clear)) as u32;
                senc_payload.extend_from_slice(&1u16.to_be_bytes());
                senc_payload.extend_from_slice(&clear.to_be_bytes());
                senc_payload.extend_from_slice(&protected.to_be_bytes());
            }
        }
        let flags = if use_subsamples { 0x02 } else { 0x00 };
        Some(make_full_box(b"senc", 0, flags, &senc_payload))
    } else {
        None
    };

    let build_moof = |trun: &[u8]| {
        let mut traf_body = Vec::new();
        traf_body.extend_from_slice(&tfhd);
        traf_body.extend_from_slice(trun);
        if let Some(s) = &senc {
            traf_body.extend_from_slice(s);
        }
        let traf = make_box(b"traf", &traf_body);
        make_box(b"moof", &traf)
    };

    let moof_len = build_moof(&trun_placeholder).len();
    let data_offset = (moof_len + 8) as i32;
    trun_payload[4..8].copy_from_slice(&data_offset.to_be_bytes());
    let trun = make_full_box(b"trun", 0, 0x00_0201, &trun_payload);
    let moof = build_moof(&trun);

    let mdat_body = vec![0xA5u8; sample_count * sample_size];
    let mdat = make_box(b"mdat", &mdat_body);

    let mut seg = Vec::with_capacity(moof.len() + mdat.len());
    seg.extend_from_slice(&moof);
    seg.extend_from_slice(&mdat);
    Bytes::from(seg)
}

fn benchmark_cenc_decryption(c: &mut Criterion) {
    let mut keys = HashMap::new();
    keys.insert(KID, KEY);
    let const_iv = [0x22u8; 16];

    // 4 MiB video segment: 120 frames (~4s @ 30fps or ~2s @ 60fps, ~34 KiB/frame).
    let video_samples = 120;
    let video_sample_size = 34 * 1024;
    let video_bytes = (video_samples * video_sample_size) as u64;

    // 512 KiB audio segment: 200 frames (~4s AAC, ~2.5 KiB/frame).
    let audio_samples = 200;
    let audio_sample_size = 2560;
    let audio_bytes = (audio_samples * audio_sample_size) as u64;

    let cases = [
        (
            "cenc_4mb_120f_sub",
            make_encrypted_init(ProtectionScheme::Cenc, 0, 0, 8, None),
            make_encrypted_segment(video_samples, video_sample_size, 8, true),
            video_bytes,
        ),
        (
            "cbc1_4mb_120f_sub",
            make_encrypted_init(ProtectionScheme::Cbc1, 0, 0, 16, None),
            make_encrypted_segment(video_samples, video_sample_size, 16, true),
            video_bytes,
        ),
        (
            "cbcs_1_9_4mb_120f_sub",
            make_encrypted_init(ProtectionScheme::Cbcs, 1, 9, 0, Some(&const_iv)),
            make_encrypted_segment(video_samples, video_sample_size, 0, true),
            video_bytes,
        ),
        (
            "cbcs_full_512kb_200f_audio",
            make_encrypted_init(ProtectionScheme::Cbcs, 0, 0, 0, Some(&const_iv)),
            make_encrypted_segment(audio_samples, audio_sample_size, 0, false),
            audio_bytes,
        ),
    ];

    let mut group = c.benchmark_group("cenc_decrypt_segment");
    let tuple_key = (KID, KEY);
    for (name, init_bytes, seg_bytes, payload_bytes) in &cases {
        let init = decrypt_init(init_bytes).unwrap().info;
        group.throughput(Throughput::Bytes(*payload_bytes));
        group.bench_with_input(
            BenchmarkId::new("inspect_and_decrypt", name),
            seg_bytes,
            |b, seg| {
                b.iter(|| {
                    let _info = inspect_media_segment(black_box(&init), black_box(seg)).unwrap();
                    let out =
                        decrypt_media_segment(black_box(&init), black_box(seg), black_box(&keys))
                            .unwrap();
                    black_box(out)
                });
            },
        );
        group.bench_with_input(
            BenchmarkId::new("prepare_and_decrypt", name),
            seg_bytes,
            |b, seg| {
                b.iter(|| {
                    let prepared =
                        PreparedMediaSegment::parse(black_box(&init), black_box(seg.clone()))
                            .unwrap();
                    let _info = prepared.key_info();
                    let out = prepared
                        .decrypt(black_box(&init), black_box(&tuple_key))
                        .unwrap();
                    black_box(out)
                });
            },
        );
    }
    group.finish();
}

criterion_group!(benches, benchmark_cenc_decryption);
criterion_main!(benches);
