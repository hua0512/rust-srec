//! End-to-end integration tests for CENC/DRM decryption in DASH and HLS fMP4
//! driven through `MesioDownloader` against a local mock HTTP origin.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aes::Aes128;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::Response;
use base64::Engine as _;
use bytes::Bytes;
use cipher::{BlockCipherEncrypt, KeyInit};
use futures::StreamExt;
use futures::future::BoxFuture;
use hls::{HlsData, M4sData, SplitReason};
use mp4::isobmff::parse_init_segment;
use mp4::merge::validate_init;

use mesio_engine::drm::{
    ContentKey, DrmConfig, KeyId, KeyProvider, KeyRequest, ProtectionScheme, StaticKeyProvider,
    format_kid,
};
use mesio_engine::{
    DownloadError, DownloadRequest, DownloadTerminal, MesioConfig, MesioDownloader,
    ProtocolSelection,
};

const VIDEO_INIT: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/video-init.mp4");
const VIDEO_1: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/video-1.m4s");
const VIDEO_2: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/video-2.m4s");
const AUDIO_INIT: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-init.mp4");
const AUDIO_1: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-1.m4s");
const AUDIO_2: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-2.m4s");
const AUDIO_3: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-3.m4s");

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
const WIDEVINE_SYSTEM_ID: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];
const CONST_IV: [u8; 16] = [0x5a; 16];

// --- Minimal local HTTP mock server ---

async fn serve(files: HashMap<String, Vec<u8>>) -> (String, tokio::task::JoinHandle<()>) {
    let files = Arc::new(files);
    let app = Router::new()
        .fallback(
            |State(files): State<Arc<HashMap<String, Vec<u8>>>>, uri: Uri| async move {
                let path = uri.path().trim_start_matches('/');
                match files.get(path) {
                    Some(body) => Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(body.clone()))
                        .unwrap(),
                    None => Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Body::empty())
                        .unwrap(),
                }
            },
        )
        .with_state(files);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

// --- Minimal ISO/IEC 23001-7 encryptor for fixtures ---

fn make_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(body);
    out
}

fn make_full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.extend_from_slice(&((u32::from(version) << 24) | (flags & 0x00ff_ffff)).to_be_bytes());
    body.extend_from_slice(payload);
    make_box(fourcc, &body)
}

fn make_pssh(system_id: &[u8; 16], kids: &[KeyId], data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(system_id);
    payload.extend_from_slice(&(kids.len() as u32).to_be_bytes());
    for kid in kids {
        payload.extend_from_slice(kid);
    }
    payload.extend_from_slice(&(data.len() as u32).to_be_bytes());
    payload.extend_from_slice(data);
    make_full_box(b"pssh", 1, 0, &payload)
}

fn read_box(data: &[u8], offset: usize, end: usize) -> Option<(usize, usize, [u8; 4], usize)> {
    if offset + 8 > end {
        return None;
    }
    let size = u32::from_be_bytes(data[offset..offset + 4].try_into().ok()?) as usize;
    let fourcc: [u8; 4] = data[offset + 4..offset + 8].try_into().ok()?;
    if size < 8 || offset + size > end {
        return None;
    }
    Some((offset, offset + size, fourcc, offset + 8))
}

#[allow(clippy::too_many_arguments)]
fn encrypt_init_fixture(
    clear: &[u8],
    is_video: bool,
    scheme: ProtectionScheme,
    crypt: u8,
    skip: u8,
    iv_size: u8,
    kid: &KeyId,
    constant_iv: Option<&[u8]>,
) -> Vec<u8> {
    let enc_fourcc = if is_video { *b"encv" } else { *b"enca" };
    let tenc_ver = if matches!(scheme, ProtectionScheme::Cbcs | ProtectionScheme::Cens) {
        1
    } else {
        0
    };
    let mut tenc_payload = vec![
        0,
        if tenc_ver >= 1 {
            (crypt << 4) | (skip & 0x0f)
        } else {
            0
        },
        1,
        iv_size,
    ];
    tenc_payload.extend_from_slice(kid);
    if iv_size == 0 {
        let civ = constant_iv.unwrap();
        tenc_payload.push(civ.len() as u8);
        tenc_payload.extend_from_slice(civ);
    }
    let tenc = make_full_box(b"tenc", tenc_ver, 0, &tenc_payload);
    let pssh = make_pssh(&WIDEVINE_SYSTEM_ID, &[*kid], b"moov-pssh");

    fn walk(
        data: &[u8],
        start: usize,
        end: usize,
        enc_fourcc: [u8; 4],
        scheme: ProtectionScheme,
        tenc: &[u8],
        pssh: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut off = start;
        while let Some((s, e, cc, body_s)) = read_box(data, off, end) {
            match &cc {
                b"moov" => {
                    let mut body = walk(data, body_s, e, enc_fourcc, scheme, tenc, pssh);
                    body.extend_from_slice(pssh);
                    out.extend_from_slice(&make_box(b"moov", &body));
                }
                b"trak" | b"mdia" | b"minf" | b"stbl" => {
                    let body = walk(data, body_s, e, enc_fourcc, scheme, tenc, pssh);
                    out.extend_from_slice(&make_box(&cc, &body));
                }
                b"stsd" => {
                    let (_, entry_e, orig_cc, entry_body_s) =
                        read_box(data, body_s + 8, e).unwrap();
                    let frma = make_box(b"frma", &orig_cc);
                    let mut schm_p = scheme.fourcc().0.to_vec();
                    schm_p.extend_from_slice(&0x0001_0000u32.to_be_bytes());
                    let schm = make_full_box(b"schm", 0, 0, &schm_p);
                    let schi = make_box(b"schi", tenc);
                    let sinf = make_box(b"sinf", &[frma, schm, schi].concat());

                    let mut enc_body = data[entry_body_s..entry_e].to_vec();
                    enc_body.extend_from_slice(&sinf);
                    let enc_entry = make_box(&enc_fourcc, &enc_body);
                    let mut stsd_p = 1u32.to_be_bytes().to_vec();
                    stsd_p.extend_from_slice(&enc_entry);
                    out.extend_from_slice(&make_full_box(b"stsd", 0, 0, &stsd_p));
                }
                _ => out.extend_from_slice(&data[s..e]),
            }
            off = e;
        }
        out
    }
    walk(clear, 0, clear.len(), enc_fourcc, scheme, &tenc, &pssh)
}

fn encrypt_ctr(key: &ContentKey, iv8: &[u8; 8], data: &mut [u8]) {
    let cipher = Aes128::new(key.into());
    let mut counter = [0u8; 16];
    counter[..8].copy_from_slice(iv8);
    let mut low = 0u64;
    let mut offset = 0;
    while offset < data.len() {
        counter[8..16].copy_from_slice(&low.to_be_bytes());
        low = low.wrapping_add(1);
        let mut block = counter.into();
        cipher.encrypt_block(&mut block);
        let ks: [u8; 16] = block.into();
        let take = 16.min(data.len() - offset);
        for i in 0..take {
            data[offset + i] ^= ks[i];
        }
        offset += take;
    }
}

fn encrypt_cbcs(key: &ContentKey, iv: [u8; 16], crypt: u8, skip: u8, data: &mut [u8]) {
    let cipher = Aes128::new(key.into());
    let full_blocks = data.len() / 16;
    let full_mode = crypt == 0 && skip == 0;
    let mut chain = iv;
    let mut idx = 0;
    while idx < full_blocks {
        let end = if full_mode {
            full_blocks
        } else {
            (idx + usize::from(crypt)).min(full_blocks)
        };
        for b in idx..end {
            let chunk = &mut data[b * 16..(b + 1) * 16];
            let mut xored = [0u8; 16];
            for i in 0..16 {
                xored[i] = chunk[i] ^ chain[i];
            }
            let mut block = xored.into();
            cipher.encrypt_block(&mut block);
            let ct: [u8; 16] = block.into();
            chunk.copy_from_slice(&ct);
            chain = ct;
        }
        if full_mode {
            break;
        }
        idx = end + usize::from(skip);
    }
}

fn encrypt_media_fixture(
    clear_media: &[u8],
    scheme: ProtectionScheme,
    key: &ContentKey,
    crypt: u8,
    skip: u8,
    constant_iv: Option<[u8; 16]>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut off = 0;
    while let Some((s, e, cc, body_s)) = read_box(clear_media, off, clear_media.len()) {
        if cc != *b"moof" {
            out.extend_from_slice(&clear_media[s..e]);
            off = e;
            continue;
        }
        let (_, mdat_e, mdat_cc, mdat_body_s) =
            read_box(clear_media, e, clear_media.len()).unwrap();
        assert_eq!(mdat_cc, *b"mdat");
        let mut mdat_buf = clear_media[mdat_body_s..mdat_e].to_vec();

        // Parse moof -> traf -> tfhd, trun.
        let mut moof_children = Vec::new();
        let mut m_off = body_s;
        while let Some(b) = read_box(clear_media, m_off, e) {
            moof_children.push(b);
            m_off = b.1;
        }
        let traf = moof_children.iter().find(|b| b.2 == *b"traf").unwrap();
        let mut traf_children = Vec::new();
        let mut t_off = traf.3;
        while let Some(b) = read_box(clear_media, t_off, traf.1) {
            traf_children.push(b);
            t_off = b.1;
        }

        let mut sample_ranges = Vec::new();
        let mut tfhd_def_sz = None;
        let mut cur = 0usize;
        for &(_, tc_e, tc_cc, tc_bs) in &traf_children {
            let b = &clear_media[tc_bs..tc_e];
            if tc_cc == *b"tfhd" {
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
                    tfhd_def_sz = Some(u32::from_be_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]));
                }
            }
            if tc_cc == *b"trun" {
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
                        u32::from_be_bytes(
                            b[p + r * row + sz_off..p + r * row + sz_off + 4]
                                .try_into()
                                .unwrap(),
                        ) as usize
                    } else {
                        tfhd_def_sz.unwrap() as usize
                    };
                    sample_ranges.push((cur, cur + sz));
                    cur += sz;
                }
            }
        }

        let mut senc_entries = Vec::new();
        for (idx, &(st, en)) in sample_ranges.iter().enumerate() {
            let sample = &mut mdat_buf[st..en];
            match scheme {
                ProtectionScheme::Cenc => {
                    let iv8 = [(idx as u8).wrapping_add(1); 8];
                    encrypt_ctr(key, &iv8, sample);
                    senc_entries.extend_from_slice(&iv8);
                }
                ProtectionScheme::Cbcs => {
                    let iv = constant_iv.unwrap();
                    encrypt_cbcs(key, iv, crypt, skip, sample);
                }
                _ => unreachable!(),
            }
        }

        let mut traf_body = Vec::new();
        let mut trun_off_pos = None;
        for &(tc_s, tc_e, tc_cc, tc_bs) in &traf_children {
            let pos_in_traf = traf_body.len();
            traf_body.extend_from_slice(&clear_media[tc_s..tc_e]);
            if tc_cc == *b"trun" {
                let flags = u32::from_be_bytes([
                    0,
                    clear_media[tc_bs + 1],
                    clear_media[tc_bs + 2],
                    clear_media[tc_bs + 3],
                ]);
                if flags & 0x01 != 0 {
                    trun_off_pos = Some(pos_in_traf + 16);
                }
            }
        }
        if scheme == ProtectionScheme::Cenc {
            let mut senc_payload = (sample_ranges.len() as u32).to_be_bytes().to_vec();
            senc_payload.extend_from_slice(&senc_entries);
            traf_body.extend_from_slice(&make_full_box(b"senc", 0, 0, &senc_payload));
        }
        let traf_box = make_box(b"traf", &traf_body);

        let mut moof_body = Vec::new();
        let mut traf_in_moof = 0usize;
        for &(mc_s, mc_e, mc_cc, _) in &moof_children {
            if mc_cc == *b"traf" {
                traf_in_moof = moof_body.len();
                moof_body.extend_from_slice(&traf_box);
            } else {
                moof_body.extend_from_slice(&clear_media[mc_s..mc_e]);
            }
        }
        let mut moof_box = make_box(b"moof", &moof_body);
        if let Some(pos_in_traf) = trun_off_pos {
            let new_off = (moof_box.len() + 8) as i32;
            let pos = 8 + traf_in_moof + 8 + pos_in_traf;
            moof_box[pos..pos + 4].copy_from_slice(&new_off.to_be_bytes());
        }
        out.extend_from_slice(&moof_box);
        out.extend_from_slice(&make_box(b"mdat", &mdat_buf));
        off = mdat_e;
    }
    out
}

/// Custom async `KeyProvider` that records every `KeyRequest` it receives.
#[derive(Debug)]
struct RecordingKeyProvider {
    keys: HashMap<KeyId, ContentKey>,
    requests: Arc<Mutex<Vec<KeyRequest>>>,
}

impl KeyProvider for RecordingKeyProvider {
    fn resolve_key<'a>(
        &'a self,
        request: &'a KeyRequest,
    ) -> BoxFuture<'a, Result<Option<ContentKey>, DownloadError>> {
        self.requests.lock().unwrap().push(request.clone());
        let found = self.keys.get(&request.kid).copied();
        Box::pin(async move { Ok(found) })
    }
}

async fn collect_stream(
    mut stream: mesio_engine::BoxMediaStream<HlsData, DownloadError>,
) -> (Vec<HlsData>, Option<DownloadError>) {
    let mut items = Vec::new();
    let mut err = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(data) => items.push(data),
            Err(e) => {
                err = Some(e);
                break;
            }
        }
    }
    (items, err)
}

#[tokio::test]
async fn dash_cenc_and_cbcs_decrypt_and_merge_to_clear_stream() {
    let manifest_pssh_b64 = base64::engine::general_purpose::STANDARD.encode(make_pssh(
        &WIDEVINE_SYSTEM_ID,
        &[KID_VIDEO],
        b"mpd-pssh",
    ));

    // Reference unencrypted output for byte-for-byte comparison.
    let clear_mpd = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2.1S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/t$Time$.m4s" initialization="v/init.mp4" timescale="12288">
        <SegmentTimeline><S t="0" d="12288" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="a/t$Time$.m4s" initialization="a/init.mp4" timescale="48000">
        <SegmentTimeline><S t="0" d="45056"/><S d="51200"/><S d="4096"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#;

    let mut clear_files = HashMap::new();
    clear_files.insert("manifest.mpd".to_owned(), clear_mpd.as_bytes().to_vec());
    clear_files.insert("v/init.mp4".to_owned(), VIDEO_INIT.to_vec());
    clear_files.insert("v/t0.m4s".to_owned(), VIDEO_1.to_vec());
    clear_files.insert("v/t12288.m4s".to_owned(), VIDEO_2.to_vec());
    clear_files.insert("a/init.mp4".to_owned(), AUDIO_INIT.to_vec());
    clear_files.insert("a/t0.m4s".to_owned(), AUDIO_1.to_vec());
    clear_files.insert("a/t45056.m4s".to_owned(), AUDIO_2.to_vec());
    clear_files.insert("a/t96256.m4s".to_owned(), AUDIO_3.to_vec());
    let (clear_base, clear_srv) = serve(clear_files).await;
    let clear_session = MesioDownloader::new(MesioConfig::default())
        .start_dash(DownloadRequest::from_url(&format!("{clear_base}/manifest.mpd")).unwrap())
        .await
        .unwrap();
    let (clear_items, clear_err) =
        tokio::time::timeout(Duration::from_secs(10), collect_stream(clear_session.items))
            .await
            .unwrap();
    assert!(clear_err.is_none());
    assert_eq!(
        clear_session.handle.join().await.unwrap(),
        DownloadTerminal::AuthoritativeEnd
    );
    clear_srv.abort();

    // Test both CENC (AES-CTR) and CBCS (AES-CBC 1:9 video + constant-IV audio without senc).
    for (scheme, v_crypt, v_skip, v_iv_size, v_civ, a_iv_size, a_civ) in [
        (ProtectionScheme::Cenc, 0, 0, 8, None, 8, None),
        (
            ProtectionScheme::Cbcs,
            1,
            9,
            0,
            Some(CONST_IV),
            0,
            Some(CONST_IV),
        ),
    ] {
        let drm_mpd = format!(
            r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013" type="static" mediaPresentationDuration="PT2.1S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="{scheme}" cenc:default_KID="10111213-1415-1617-1819-1a1b1c1d1e1f"/>
      <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed">
        <cenc:pssh>{manifest_pssh_b64}</cenc:pssh>
      </ContentProtection>
      <SegmentTemplate media="v/t$Time$.m4s" initialization="v/init.mp4" timescale="12288">
        <SegmentTimeline><S t="0" d="12288" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="{scheme}" cenc:default_KID="20212223-2425-2627-2829-2a2b2c2d2e2f"/>
      <SegmentTemplate media="a/t$Time$.m4s" initialization="a/init.mp4" timescale="48000">
        <SegmentTimeline><S t="0" d="45056"/><S d="51200"/><S d="4096"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#
        );

        let mut files = HashMap::new();
        files.insert("manifest.mpd".to_owned(), drm_mpd.into_bytes());
        files.insert(
            "v/init.mp4".to_owned(),
            encrypt_init_fixture(
                VIDEO_INIT,
                true,
                scheme,
                v_crypt,
                v_skip,
                v_iv_size,
                &KID_VIDEO,
                v_civ.as_ref().map(|v| v.as_slice()),
            ),
        );
        files.insert(
            "v/t0.m4s".to_owned(),
            encrypt_media_fixture(VIDEO_1, scheme, &KEY_VIDEO, v_crypt, v_skip, v_civ),
        );
        files.insert(
            "v/t12288.m4s".to_owned(),
            encrypt_media_fixture(VIDEO_2, scheme, &KEY_VIDEO, v_crypt, v_skip, v_civ),
        );
        files.insert(
            "a/init.mp4".to_owned(),
            encrypt_init_fixture(
                AUDIO_INIT,
                false,
                scheme,
                0,
                0,
                a_iv_size,
                &KID_AUDIO,
                a_civ.as_ref().map(|v| v.as_slice()),
            ),
        );
        files.insert(
            "a/t0.m4s".to_owned(),
            encrypt_media_fixture(AUDIO_1, scheme, &KEY_AUDIO, 0, 0, a_civ),
        );
        files.insert(
            "a/t45056.m4s".to_owned(),
            encrypt_media_fixture(AUDIO_2, scheme, &KEY_AUDIO, 0, 0, a_civ),
        );
        files.insert(
            "a/t96256.m4s".to_owned(),
            encrypt_media_fixture(AUDIO_3, scheme, &KEY_AUDIO, 0, 0, a_civ),
        );

        let (base, srv) = serve(files).await;
        let url = format!("{base}/manifest.mpd");

        // 1. Without DrmConfig: refused at start with Unsupported.
        let err = MesioDownloader::new(MesioConfig::default())
            .start_dash(DownloadRequest::from_url(&url).unwrap())
            .await
            .err()
            .expect("must refuse DRM when disabled");
        assert!(matches!(
            err,
            DownloadError::Unsupported {
                protocol: "dash",
                ..
            }
        ));

        // 2. With custom KeyProvider: decrypts, merges identically, passes manifest + moov PSSH.
        let requests = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(RecordingKeyProvider {
            keys: [(KID_VIDEO, KEY_VIDEO), (KID_AUDIO, KEY_AUDIO)]
                .into_iter()
                .collect(),
            requests: Arc::clone(&requests),
        });
        let config = MesioConfig::default().with_drm(DrmConfig::with_provider(provider));
        let session = MesioDownloader::new(config)
            .start_dash(DownloadRequest::from_url(&url).unwrap())
            .await
            .unwrap();
        let (items, stream_err) =
            tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
                .await
                .unwrap();
        assert!(stream_err.is_none(), "{scheme}: {stream_err:?}");
        assert_eq!(
            session.handle.join().await.unwrap(),
            DownloadTerminal::AuthoritativeEnd
        );

        // Decrypted merged bytes match the unencrypted reference stream bit-for-bit!
        let collect_bytes = |list: &[HlsData]| -> Vec<u8> {
            let mut out = Vec::new();
            for item in list {
                match item {
                    HlsData::M4sData(M4sData::InitSegment(init)) => {
                        out.extend_from_slice(&init.data)
                    }
                    HlsData::M4sData(M4sData::Segment(seg)) => out.extend_from_slice(&seg.data),
                    HlsData::EndMarker(reason) => {
                        assert_eq!(*reason, Some(SplitReason::EndOfStream))
                    }
                    other => panic!("unexpected item {other:?}"),
                }
            }
            out
        };
        assert_eq!(
            collect_bytes(&items),
            collect_bytes(&clear_items),
            "decrypted DASH {scheme} stream must match clear reference byte-for-byte"
        );

        {
            let recorded = requests.lock().unwrap();
            assert_eq!(
                recorded.len(),
                2,
                "single-flight key cache must resolve each KID once"
            );
            let video_req = recorded.iter().find(|r| r.kid == KID_VIDEO).unwrap();
            assert_eq!(video_req.scheme, Some(scheme));
            assert!(
                video_req
                    .pssh_boxes
                    .iter()
                    .any(|p| p.data.as_ref() == b"mpd-pssh"),
                "KeyRequest must carry manifest <cenc:pssh>"
            );
            assert!(
                video_req
                    .pssh_boxes
                    .iter()
                    .any(|p| p.data.as_ref() == b"moov-pssh"),
                "KeyRequest must carry moov pssh"
            );
        }

        // 3. Missing leader key: fails cleanly with Decryption error naming the missing KID.
        let missing_cfg = MesioConfig::default().with_drm(DrmConfig::with_static_keys(
            StaticKeyProvider::new().with_key(KID_AUDIO, KEY_AUDIO),
        ));
        let fail_session = MesioDownloader::new(missing_cfg)
            .start_dash(DownloadRequest::from_url(&url).unwrap())
            .await
            .unwrap();
        let (fail_items, fail_err) =
            tokio::time::timeout(Duration::from_secs(10), collect_stream(fail_session.items))
                .await
                .unwrap();
        assert!(
            fail_items.is_empty(),
            "must not emit stray init on missing key"
        );
        let fail_err = fail_err.expect("must fail with Decryption error");
        assert!(
            matches!(&fail_err, DownloadError::Decryption { reason } if reason.contains(&format_kid(&KID_VIDEO))),
            "unexpected error: {fail_err:?}"
        );
        assert!(matches!(
            fail_session.handle.join().await.unwrap(),
            DownloadTerminal::PipelineError(_)
        ));

        srv.abort();
    }
}

#[tokio::test]
async fn hls_fmp4_sample_aes_and_sample_aes_ctr_decrypt_end_to_end() {
    let widevine_pssh_b64 = base64::engine::general_purpose::STANDARD.encode(make_pssh(
        &WIDEVINE_SYSTEM_ID,
        &[KID_VIDEO],
        b"hls-data-pssh",
    ));

    for (method, scheme, crypt, skip, iv_size, civ) in [
        ("SAMPLE-AES-CTR", ProtectionScheme::Cenc, 0, 0, 8, None),
        (
            "SAMPLE-AES",
            ProtectionScheme::Cbcs,
            1,
            9,
            0,
            Some(CONST_IV),
        ),
    ] {
        let playlist = format!(
            "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-KEY:METHOD={method},URI=\"skd://fairplay-key\",KEYFORMAT=\"com.apple.streamingkeydelivery\",KEYFORMATVERSIONS=\"1\"
#EXT-X-KEY:METHOD={method},URI=\"data:text/plain;base64,{widevine_pssh_b64}\",KEYID=0x101112131415161718191a1b1c1d1e1f,KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\",KEYFORMATVERSIONS=\"1\"
#EXT-X-MAP:URI=\"init.mp4\"
#EXTINF:1.0,
seg1.m4s
#EXTINF:1.0,
seg2.m4s
#EXT-X-ENDLIST
"
        );

        let mut files = HashMap::new();
        files.insert("stream.m3u8".to_owned(), playlist.into_bytes());
        files.insert(
            "init.mp4".to_owned(),
            encrypt_init_fixture(
                VIDEO_INIT,
                true,
                scheme,
                crypt,
                skip,
                iv_size,
                &KID_VIDEO,
                civ.as_ref().map(|v| v.as_slice()),
            ),
        );
        files.insert(
            "seg1.m4s".to_owned(),
            encrypt_media_fixture(VIDEO_1, scheme, &KEY_VIDEO, crypt, skip, civ),
        );
        files.insert(
            "seg2.m4s".to_owned(),
            encrypt_media_fixture(VIDEO_2, scheme, &KEY_VIDEO, crypt, skip, civ),
        );

        let (base, srv) = serve(files).await;
        let url = format!("{base}/stream.m3u8");

        // 1. Without DrmConfig: fails terminally (existing unsupported behavior).
        let disabled_session = MesioDownloader::new(MesioConfig::default())
            .start_hls(
                DownloadRequest::from_url(&url)
                    .unwrap()
                    .with_protocol(ProtocolSelection::Hls(Default::default())),
            )
            .await
            .unwrap();
        let (disabled_items, disabled_err) = tokio::time::timeout(
            Duration::from_secs(10),
            collect_stream(disabled_session.items),
        )
        .await
        .unwrap();
        assert!(disabled_items.is_empty());
        assert!(disabled_err.is_some());

        // 2. With DrmConfig: decrypts init + both media segments cleanly.
        let requests = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(RecordingKeyProvider {
            keys: [(KID_VIDEO, KEY_VIDEO)].into_iter().collect(),
            requests: Arc::clone(&requests),
        });
        let config = MesioConfig::default().with_drm(DrmConfig::with_provider(provider));
        let session = MesioDownloader::new(config)
            .start_hls(DownloadRequest::from_url(&url).unwrap())
            .await
            .unwrap();
        let (items, err) =
            tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
                .await
                .unwrap();
        assert!(err.is_none(), "{method}: {err:?}");
        assert_eq!(
            session.handle.join().await.unwrap(),
            DownloadTerminal::AuthoritativeEnd
        );

        // Expect: 1 clear InitSegment + 2 clear Segments + EndMarker.
        assert_eq!(items.len(), 4);
        let HlsData::M4sData(M4sData::InitSegment(init)) = &items[0] else {
            panic!("expected InitSegment first");
        };
        assert_eq!(
            parse_init_segment(&init.data).video_codec,
            Some(mp4::VideoCodec::H264)
        );
        assert_eq!(validate_init(&init.data).unwrap(), 1);

        let HlsData::M4sData(M4sData::Segment(seg1)) = &items[1] else {
            panic!("expected Segment 1");
        };
        let HlsData::M4sData(M4sData::Segment(seg2)) = &items[2] else {
            panic!("expected Segment 2");
        };
        // Re-parse decrypted segments through mp4::merge and verify decrypted
        // fragment bytes match the clear reference byte-for-byte.
        let merged = mp4::merge::merge_init(std::slice::from_ref(&init.data)).unwrap();
        let dec_f1 = merged.parse_media_segment(0, &seg1.data, 0).unwrap();
        let dec_f2 = merged.parse_media_segment(0, &seg2.data, 0).unwrap();
        let orig_merged = mp4::merge::merge_init(&[Bytes::from_static(VIDEO_INIT)]).unwrap();
        let orig_f1 = orig_merged
            .parse_media_segment(0, &Bytes::from_static(VIDEO_1), 0)
            .unwrap();
        let orig_f2 = orig_merged
            .parse_media_segment(0, &Bytes::from_static(VIDEO_2), 0)
            .unwrap();
        let serialize_frag = |frag| {
            let mut buf = Vec::new();
            mp4::merge::FragmentWriter::new()
                .write(frag, &mut buf)
                .unwrap();
            buf
        };
        assert_eq!(
            serialize_frag(dec_f1[0].clone()),
            serialize_frag(orig_f1[0].clone())
        );
        assert_eq!(
            serialize_frag(dec_f2[0].clone()),
            serialize_frag(orig_f2[0].clone())
        );

        {
            let recorded = requests.lock().unwrap();
            assert_eq!(recorded.len(), 1);
            assert_eq!(recorded[0].kid, KID_VIDEO);
            assert_eq!(recorded[0].scheme, Some(scheme));
            assert!(
                recorded[0]
                    .pssh_boxes
                    .iter()
                    .any(|p| p.data.as_ref() == b"hls-data-pssh"),
                "HLS data: URI PSSH must reach KeyProvider"
            );
        }

        // 3. Missing key fails cleanly with zero emitted init segments.
        let wrong_key =
            DrmConfig::with_static_keys(StaticKeyProvider::new().with_key(KID_AUDIO, KEY_AUDIO));
        let fail_session = MesioDownloader::new(MesioConfig::default().with_drm(wrong_key))
            .start_hls(DownloadRequest::from_url(&url).unwrap())
            .await
            .unwrap();
        let (fail_items, fail_err) =
            tokio::time::timeout(Duration::from_secs(10), collect_stream(fail_session.items))
                .await
                .unwrap();
        assert!(fail_items.is_empty());
        assert!(matches!(
            fail_err,
            Some(DownloadError::Decryption { reason }) if reason.contains(&format_kid(&KID_VIDEO))
        ));
        assert!(matches!(
            fail_session.handle.join().await.unwrap(),
            DownloadTerminal::PipelineError(_)
        ));

        srv.abort();
    }
}

#[tokio::test]
async fn hls_mpeg_ts_sample_aes_is_refused_even_when_drm_is_enabled() {
    let playlist = "\
#EXTM3U
#EXT-X-VERSION:5
#EXT-X-TARGETDURATION:2
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"https://example.com/key.bin\"
#EXTINF:1.0,
seg0.ts
#EXT-X-ENDLIST
";
    let mut files = HashMap::new();
    files.insert("stream.m3u8".to_owned(), playlist.as_bytes().to_vec());
    files.insert("seg0.ts".to_owned(), vec![0x47; 188]);
    let (base, srv) = serve(files).await;

    let drm = DrmConfig::with_static_keys(StaticKeyProvider::new().with_default_key(KEY_VIDEO));
    let session = MesioDownloader::new(MesioConfig::default().with_drm(drm))
        .start_hls(DownloadRequest::from_url(&format!("{base}/stream.m3u8")).unwrap())
        .await
        .unwrap();
    let (items, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(items.is_empty());
    let err = err.expect("MPEG-TS SAMPLE-AES must fail");
    assert!(
        matches!(
            &err,
            DownloadError::Unsupported {
                protocol: "hls",
                feature,
            } if feature.contains("SAMPLE-AES on MPEG-TS")
        ),
        "unexpected error: {err:?}"
    );
    srv.abort();
}

#[tokio::test]
async fn manifest_kid_fallback_and_zero_kid_cache_isolation() {
    const ZERO_KID: KeyId = [0u8; 16];

    // 1. DASH tracks with all-zero `moov/tenc` default_KID resolve via manifest
    //    `cenc:default_KID` and deduplicate identical PSSH boxes across MPD and moov.
    let shared_pssh_bytes = make_pssh(&WIDEVINE_SYSTEM_ID, &[ZERO_KID], b"moov-pssh");
    let shared_pssh_b64 = base64::engine::general_purpose::STANDARD.encode(&shared_pssh_bytes);
    let mpd = format!(
        r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013" type="static" mediaPresentationDuration="PT2.1S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc" cenc:default_KID="10111213-1415-1617-1819-1a1b1c1d1e1f"/>
      <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed">
        <cenc:pssh>{shared_pssh_b64}</cenc:pssh>
      </ContentProtection>
      <SegmentTemplate media="v/t$Time$.m4s" initialization="v/init.mp4" timescale="12288">
        <SegmentTimeline><S t="0" d="12288" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc" cenc:default_KID="20212223-2425-2627-2829-2a2b2c2d2e2f"/>
      <SegmentTemplate media="a/t$Time$.m4s" initialization="a/init.mp4" timescale="48000">
        <SegmentTimeline><S t="0" d="45056"/><S d="51200"/><S d="4096"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#
    );

    let mut files = HashMap::new();
    files.insert("stream.mpd".to_owned(), mpd.into_bytes());
    files.insert(
        "v/init.mp4".to_owned(),
        encrypt_init_fixture(
            VIDEO_INIT,
            true,
            ProtectionScheme::Cenc,
            0,
            0,
            8,
            &ZERO_KID,
            None,
        ),
    );
    files.insert(
        "v/t0.m4s".to_owned(),
        encrypt_media_fixture(VIDEO_1, ProtectionScheme::Cenc, &KEY_VIDEO, 0, 0, None),
    );
    files.insert(
        "v/t12288.m4s".to_owned(),
        encrypt_media_fixture(VIDEO_2, ProtectionScheme::Cenc, &KEY_VIDEO, 0, 0, None),
    );
    files.insert(
        "a/init.mp4".to_owned(),
        encrypt_init_fixture(
            AUDIO_INIT,
            false,
            ProtectionScheme::Cenc,
            0,
            0,
            8,
            &ZERO_KID,
            None,
        ),
    );
    files.insert(
        "a/t0.m4s".to_owned(),
        encrypt_media_fixture(AUDIO_1, ProtectionScheme::Cenc, &KEY_AUDIO, 0, 0, None),
    );
    files.insert(
        "a/t45056.m4s".to_owned(),
        encrypt_media_fixture(AUDIO_2, ProtectionScheme::Cenc, &KEY_AUDIO, 0, 0, None),
    );
    files.insert(
        "a/t96256.m4s".to_owned(),
        encrypt_media_fixture(AUDIO_3, ProtectionScheme::Cenc, &KEY_AUDIO, 0, 0, None),
    );

    let (base, srv) = serve(files).await;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(RecordingKeyProvider {
        keys: [(KID_VIDEO, KEY_VIDEO), (KID_AUDIO, KEY_AUDIO)]
            .into_iter()
            .collect(),
        requests: Arc::clone(&requests),
    });
    let session =
        MesioDownloader::new(MesioConfig::default().with_drm(DrmConfig::with_provider(provider)))
            .start_dash(DownloadRequest::from_url(&format!("{base}/stream.mpd")).unwrap())
            .await
            .unwrap();
    let (items, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(err.is_none(), "{err:?}");
    assert_eq!(
        session.handle.join().await.unwrap(),
        DownloadTerminal::AuthoritativeEnd
    );
    assert!(items.len() >= 3);
    {
        let recorded = requests.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        let v_req = recorded
            .iter()
            .find(|r| r.kid == KID_VIDEO)
            .expect("video manifest KID");
        assert!(
            recorded.iter().any(|r| r.kid == KID_AUDIO),
            "audio manifest KID"
        );
        // Duplicate PSSH in MPD + moov must be deduplicated.
        let matching = v_req
            .pssh_boxes
            .iter()
            .filter(|p| p.data.as_ref() == b"moov-pssh")
            .count();
        assert_eq!(matching, 1, "PSSH boxes must be deduplicated");
    }
    srv.abort();

    // 2. HLS fMP4 with all-zero `tenc` KID and NO manifest `KEYID` across rotated
    //    `#EXT-X-KEY` URIs must bypass `[0u8; 16]` caching so each URI gets its own key.
    #[derive(Debug)]
    struct UriKeyProvider {
        calls: Arc<Mutex<Vec<Option<String>>>>,
    }
    impl KeyProvider for UriKeyProvider {
        fn resolve_key<'a>(
            &'a self,
            request: &'a KeyRequest,
        ) -> futures::future::BoxFuture<'a, Result<Option<ContentKey>, DownloadError>> {
            self.calls.lock().unwrap().push(request.key_uri.clone());
            let key = match request.key_uri.as_deref() {
                Some("skd://key-1") => Some(KEY_VIDEO),
                Some("skd://key-2") => Some(KEY_AUDIO),
                _ => None,
            };
            Box::pin(async move { Ok(key) })
        }
    }

    let playlist = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-MAP:URI=\"init.mp4\"
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key-1\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXTINF:1.0,
seg1.m4s
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key-2\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXTINF:1.0,
seg2.m4s
#EXT-X-ENDLIST
";
    let mut hls_files = HashMap::new();
    hls_files.insert("stream.m3u8".to_owned(), playlist.as_bytes().to_vec());
    hls_files.insert(
        "init.mp4".to_owned(),
        encrypt_init_fixture(
            VIDEO_INIT,
            true,
            ProtectionScheme::Cbcs,
            1,
            9,
            0,
            &ZERO_KID,
            Some(&CONST_IV),
        ),
    );
    hls_files.insert(
        "seg1.m4s".to_owned(),
        encrypt_media_fixture(
            VIDEO_1,
            ProtectionScheme::Cbcs,
            &KEY_VIDEO,
            1,
            9,
            Some(CONST_IV),
        ),
    );
    hls_files.insert(
        "seg2.m4s".to_owned(),
        encrypt_media_fixture(
            VIDEO_2,
            ProtectionScheme::Cbcs,
            &KEY_AUDIO,
            1,
            9,
            Some(CONST_IV),
        ),
    );
    let (base, srv) = serve(hls_files).await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(UriKeyProvider {
        calls: Arc::clone(&calls),
    });
    let session =
        MesioDownloader::new(MesioConfig::default().with_drm(DrmConfig::with_provider(provider)))
            .start_hls(DownloadRequest::from_url(&format!("{base}/stream.m3u8")).unwrap())
            .await
            .unwrap();
    let (items, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(err.is_none(), "{err:?}");
    assert_eq!(items.len(), 4);
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            Some("skd://key-1".to_owned()),
            Some("skd://key-2".to_owned())
        ]
    );
    srv.abort();
}

#[tokio::test]
async fn hls_drm_enabled_preserves_aes128_ts_with_sidecar_and_keyformat_scoping() {
    use aes::Aes128;
    use cbc::Encryptor;
    use cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};

    // 1. Valid AES-128 MPEG-TS stream with a FairPlay SAMPLE-AES sidecar key must
    //    still decrypt cleanly when DrmConfig is enabled.
    let ts_plain = vec![0x47u8; 188];
    let iv = [0u8; 16];
    let mut ts_enc = vec![0u8; 188 + 16];
    let enc_len = Encryptor::<Aes128>::new((&KEY_VIDEO).into(), (&iv).into())
        .encrypt_padded_b2b::<Pkcs7>(&ts_plain, &mut ts_enc)
        .unwrap()
        .len();
    ts_enc.truncate(enc_len);

    let ts_playlist = "\
#EXTM3U
#EXT-X-VERSION:5
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://fairplay-sidecar\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXTINF:1.0,
seg0.ts
#EXT-X-ENDLIST
";
    let mut ts_files = HashMap::new();
    ts_files.insert("stream.m3u8".to_owned(), ts_playlist.as_bytes().to_vec());
    ts_files.insert("key.bin".to_owned(), KEY_VIDEO.to_vec());
    ts_files.insert("seg0.ts".to_owned(), ts_enc);
    let (base, srv) = serve(ts_files).await;

    let drm = DrmConfig::with_static_keys(StaticKeyProvider::new().with_default_key(KEY_AUDIO));
    let session = MesioDownloader::new(MesioConfig::default().with_drm(drm))
        .start_hls(DownloadRequest::from_url(&format!("{base}/stream.m3u8")).unwrap())
        .await
        .unwrap();
    let (items, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(
        err.is_none(),
        "AES-128 TS with DRM sidecar must succeed: {err:?}"
    );
    assert_eq!(items.len(), 2);
    let HlsData::TsData(seg) = &items[0] else {
        panic!("expected TsData");
    };
    assert_eq!(seg.data().as_ref(), ts_plain.as_slice());
    srv.abort();

    // 2. HLS fMP4 declaring a relative `#EXT-X-KEY` URI on seg0 (with playlist query
    //    params) and rotating a second `KEYFORMAT` on seg1 must resolve relative URI
    //    + inherit query params on seg0 AND preserve the first `KEYFORMAT` on seg1.
    let wv_pssh_1 = base64::engine::general_purpose::STANDARD.encode(make_pssh(
        &WIDEVINE_SYSTEM_ID,
        &[KID_VIDEO],
        b"wv-1",
    ));
    let wv_pssh_2 = base64::engine::general_purpose::STANDARD.encode(make_pssh(
        &WIDEVINE_SYSTEM_ID,
        &[KID_AUDIO],
        b"wv-2",
    ));
    let fmp4_playlist = format!(
        "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-MAP:URI=\"init.mp4\"
#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"keys/fairplay?k=1\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:text/plain;base64,{wv_pssh_1}\",KEYID=0x101112131415161718191a1b1c1d1e1f,KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"
#EXTINF:1.0,
seg1.m4s
#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:text/plain;base64,{wv_pssh_2}\",KEYID=0x202122232425262728292a2b2c2d2e2f,KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"
#EXTINF:1.0,
seg2.m4s
#EXT-X-ENDLIST
"
    );
    let mut fmp4_files = HashMap::new();
    fmp4_files.insert("sub/stream.m3u8".to_owned(), fmp4_playlist.into_bytes());
    fmp4_files.insert(
        "sub/init.mp4".to_owned(),
        encrypt_init_fixture(
            VIDEO_INIT,
            true,
            ProtectionScheme::Cenc,
            0,
            0,
            8,
            &[0u8; 16],
            None,
        ),
    );
    fmp4_files.insert(
        "sub/seg1.m4s".to_owned(),
        encrypt_media_fixture(VIDEO_1, ProtectionScheme::Cenc, &KEY_VIDEO, 0, 0, None),
    );
    fmp4_files.insert(
        "sub/seg2.m4s".to_owned(),
        encrypt_media_fixture(VIDEO_2, ProtectionScheme::Cenc, &KEY_AUDIO, 0, 0, None),
    );
    let (base, srv) = serve(fmp4_files).await;

    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(RecordingKeyProvider {
        keys: [(KID_VIDEO, KEY_VIDEO), (KID_AUDIO, KEY_AUDIO)]
            .into_iter()
            .collect(),
        requests: Arc::clone(&requests),
    });
    let session =
        MesioDownloader::new(MesioConfig::default().with_drm(DrmConfig::with_provider(provider)))
            .start_hls(
                DownloadRequest::from_url(&format!("{base}/sub/stream.m3u8?token=abc")).unwrap(),
            )
            .await
            .unwrap();
    let (items, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(err.is_none(), "{err:?}");
    assert_eq!(items.len(), 4);

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    let expected_uri = format!("{base}/sub/keys/fairplay?k=1&token=abc");
    assert_eq!(recorded[0].kid, KID_VIDEO);
    assert_eq!(recorded[0].key_uri.as_deref(), Some(expected_uri.as_str()));
    assert_eq!(recorded[0].manifest_keys.len(), 2);
    assert_eq!(
        recorded[0].manifest_keys[0].uri.as_deref(),
        Some(expected_uri.as_str())
    );
    assert_eq!(recorded[0].manifest_keys[1].key_id, Some(KID_VIDEO));
    assert!(
        recorded[0]
            .pssh_boxes
            .iter()
            .any(|p| p.data.as_ref() == b"wv-1")
    );
    // Segment 1 rotated only Widevine: FairPlay resolved URI must remain active!
    assert_eq!(recorded[1].kid, KID_AUDIO);
    assert_eq!(recorded[1].key_uri.as_deref(), Some(expected_uri.as_str()));
    assert_eq!(recorded[1].manifest_keys.len(), 2);
    assert_eq!(
        recorded[1].manifest_keys[0].uri.as_deref(),
        Some(expected_uri.as_str())
    );
    assert_eq!(recorded[1].manifest_keys[1].key_id, Some(KID_AUDIO));
    assert!(
        recorded[1]
            .pssh_boxes
            .iter()
            .any(|p| p.data.as_ref() == b"wv-2")
    );
    srv.abort();
}

#[tokio::test]
async fn key_provider_http_and_rate_limit_errors_preserve_classification() {
    use futures::future::BoxFuture;
    use mesio_engine::drm::{ContentKey, KeyProvider, KeyRequest};

    #[derive(Debug)]
    struct FailingProvider {
        rate_limited: bool,
    }

    impl KeyProvider for FailingProvider {
        fn resolve_key<'a>(
            &'a self,
            _request: &'a KeyRequest,
        ) -> BoxFuture<'a, Result<Option<ContentKey>, DownloadError>> {
            Box::pin(async move {
                if self.rate_limited {
                    Err(DownloadError::rate_limited(
                        reqwest::StatusCode::TOO_MANY_REQUESTS,
                        "https://license.example/drm",
                        "DRM license",
                        Duration::from_secs(30),
                    ))
                } else {
                    Err(DownloadError::http_status(
                        reqwest::StatusCode::FORBIDDEN,
                        "https://license.example/drm",
                        "DRM license",
                    ))
                }
            })
        }
    }

    let playlist = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-MAP:URI=\"init.mp4\"
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"bili://101112131415161718191a1b1c1d1e1f\",KEYFORMAT=\"com.bilibili.drm\"
#EXTINF:1.0,
seg1.m4s
#EXT-X-ENDLIST
";
    let cbcs_iv = [0x42u8; 16];
    let mut files = HashMap::new();
    files.insert("stream.m3u8".to_owned(), playlist.as_bytes().to_vec());
    files.insert(
        "init.mp4".to_owned(),
        encrypt_init_fixture(
            VIDEO_INIT,
            true,
            ProtectionScheme::Cbcs,
            1,
            9,
            0,
            &KID_VIDEO,
            Some(&cbcs_iv),
        ),
    );
    files.insert(
        "seg1.m4s".to_owned(),
        encrypt_media_fixture(
            VIDEO_1,
            ProtectionScheme::Cbcs,
            &KEY_VIDEO,
            1,
            9,
            Some(cbcs_iv),
        ),
    );
    let (base, srv) = serve(files).await;

    let session = MesioDownloader::new(MesioConfig::default().with_drm(DrmConfig::with_provider(
        Arc::new(FailingProvider {
            rate_limited: false,
        }),
    )))
    .start_hls(DownloadRequest::from_url(&format!("{base}/stream.m3u8")).unwrap())
    .await
    .unwrap();
    let (_, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(
        matches!(
            err,
            Some(DownloadError::HttpStatus {
                status: reqwest::StatusCode::FORBIDDEN,
                ..
            })
        ),
        "expected HTTP 403 to propagate, got {err:?}"
    );

    let session = MesioDownloader::new(MesioConfig::default().with_drm(DrmConfig::with_provider(
        Arc::new(FailingProvider { rate_limited: true }),
    )))
    .start_hls(DownloadRequest::from_url(&format!("{base}/stream.m3u8")).unwrap())
    .await
    .unwrap();
    let (_, err) = tokio::time::timeout(Duration::from_secs(10), collect_stream(session.items))
        .await
        .unwrap();
    assert!(
        matches!(
            err,
            Some(DownloadError::RateLimited {
                status: reqwest::StatusCode::TOO_MANY_REQUESTS,
                ..
            })
        ),
        "expected RateLimited to propagate, got {err:?}"
    );

    srv.abort();
}
