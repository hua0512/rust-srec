#![no_main]

use std::sync::LazyLock;

use bytes::Bytes;
use libfuzzer_sys::fuzz_target;
use mp4::isobmff::{ParseOptions, parse_init_segment_with_options};
use mp4::merge::merge_init;
use mp4::timing::InitTiming;

static TIMING: LazyLock<InitTiming> = LazyLock::new(|| {
    let video = Bytes::from_static(include_bytes!("../../tests/fixtures/dash/video-init.mp4"));
    let audio = Bytes::from_static(include_bytes!("../../tests/fixtures/dash/audio-init.mp4"));
    let merged = merge_init(&[video, audio]).expect("fixture inits merge");
    InitTiming::from_init(merged.data()).expect("merged init has timing tracks")
});

fuzz_target!(|data: &[u8]| {
    let data = Bytes::copy_from_slice(data);

    let info = parse_init_segment_with_options(
        &data,
        ParseOptions {
            include_resolution: true,
        },
    );
    let _ = info.video_config_bytes();
    let _ = info.audio_config_bytes();
    let _ = info.video_codec_info(0);
    let _ = info.audio_codec_info(0);

    if let Some(timing) = InitTiming::from_init(&data) {
        let _ = timing.probe_segment(&data);
    }
    let _ = TIMING.probe_segment(&data);
});
