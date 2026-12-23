//! Parsers that run on stream data: once per keyframe for parameter sets, and
//! over every frame for the NAL unit and OBU iterators.

use std::hint::black_box;

use codecs::{VideoCodec, VideoConfig};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

/// x264 High at 1920x1080, interlaced.
const H264_SPS: &[u8] = b"\x67\x64\x00\x28\xac\xd9\x40\x78\x04\x4f\xde\x02\x20\x00\x00\x03\x00\x20\
    \x00\x00\x06\x43\xe2\xc5\xb2\xc0";
/// x265 Main at 1366x768.
const H265_SPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x78\
    \xa0\x02\xac\x80\x30\x1d\x79\x65\x66\x92\x4c\xaf\x0e\x68\x08\x00\x00\x03\x00\x08\x00\x00\x03\
    \x00\xc8\x40";

const SLICE_LEN: usize = 16 * 1024;

/// Deterministic slice data without a zero byte, so without start codes.
fn slice_data() -> Vec<u8> {
    let mut state = 0x9e37_79b9_u32;
    std::iter::repeat_with(|| {
        state = state.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        (state >> 24) as u8 | 1
    })
    .take(SLICE_LEN)
    .collect()
}

fn headers(c: &mut Criterion) {
    c.bench_function("h264_sps", |b| {
        b.iter(|| h264::Sps::parse(black_box(H264_SPS)));
    });
    c.bench_function("h265_sps", |b| {
        b.iter(|| h265::Sps::parse(black_box(H265_SPS)));
    });
    // An `hvcC` without its VPS and PPS, as FLV and MP4 have it.
    let mut record = Vec::new();
    h265::HevcDecoderConfigurationRecord::from_parameter_sets(&[], H265_SPS, &[])
        .and_then(|config| config.write(&mut record))
        .expect("the SPS is valid");
    c.bench_function("hvcc", |b| {
        b.iter(|| VideoConfig::parse(VideoCodec::H265, black_box(&record)));
    });
}

fn iterators(c: &mut Criterion) {
    let slice = slice_data();

    let access_unit = [&slice[..]; 4].map(|slice| [&[0, 0, 0, 1, 0x65], slice].concat());
    let access_unit = access_unit.concat();
    let mut group = c.benchmark_group("iterators");
    group.throughput(Throughput::Bytes(access_unit.len() as u64));
    group.bench_function("annex_b", |b| {
        b.iter(|| h264::nal_units(black_box(&access_unit)).count());
    });

    // Sixteen frame OBUs with a two-byte size, which are only stepped over.
    let mut sample = Vec::new();
    for _ in 0..16 {
        sample.extend_from_slice(&[0x32, 0x80, 0x08]);
        sample.extend_from_slice(&slice[..1024]);
    }
    group.throughput(Throughput::Elements(16));
    group.bench_function("obus", |b| {
        b.iter(|| av1::obus(black_box(&sample)).filter(Result::is_ok).count());
    });
    group.finish();
}

criterion_group!(benches, headers, iterators);
criterion_main!(benches);
