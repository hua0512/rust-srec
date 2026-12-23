use h26x::{ColourDescription, VideoFormat, VideoSignal};
use media_types::SampleAspectRatio;

use super::*;

/// x264 Constrained Baseline at 638x358.
const BASELINE: &str = "6742c01ed900a02fea6c0440000003004000000c83c58b92";
/// x264 High 4:2:2, 10 bits.
const HIGH_422: &str = "677a001fb6cd9405005bb011000003000100000300320f183196";
/// x264 with an overscan indication and an HLG colour description.
const HLG: &str = "6764000aacd9420bf9701f70912094000003000400000300503c489658";
/// x264, interlaced, with NAL HRD parameters and picture timing.
const HRD: &str = "67640015acd941433f26022000007d20001d4c0c10003d080030d5361807c50a6580";
/// High 4:2:0 with four explicit scaling lists of which two end early,
/// `pic_order_cnt_type` 1, field coding, cropping on both axes and a ratio from
/// the table.
const CRAFTED: &str = "67640028a6984006400fe07892492492538b0908421084210842108421084210842108\
    42108421084210842108421084210842108421084210842422542a20812000088b8180f0089d3bc38020";

fn hex(digits: &str) -> Vec<u8> {
    let (pairs, odd) = digits.as_bytes().as_chunks::<2>();
    assert!(odd.is_empty());
    let digit = |byte: u8| (byte as char).to_digit(16).unwrap() as u8;
    pairs
        .iter()
        .map(|&[high, low]| digit(high) << 4 | digit(low))
        .collect()
}

fn geometry(width: u32, height: u32, num: u32, den: u32) -> VideoGeometry {
    VideoGeometry {
        sar: SampleAspectRatio::new(num, den),
        ..VideoGeometry::new(width, height)
    }
}

// The values are those that FFmpeg's `trace_headers` filter reads.
#[test]
fn every_element_is_read() {
    let sps = Sps::parse(&hex(HRD)).unwrap();
    let expected = Sps {
        nal_ref_idc: 3,
        profile_idc: 100,
        constraint_flags: 0,
        level_idc: 21,
        seq_parameter_set_id: 0,
        chroma_format: Some(ChromaFormat {
            chroma_format_idc: 1,
            separate_colour_plane_flag: false,
            bit_depth_luma_minus8: 0,
            bit_depth_chroma_minus8: 0,
            qpprime_y_zero_transform_bypass_flag: false,
            scaling_lists: vec![],
        }),
        log2_max_frame_num_minus4: 0,
        pic_order_cnt: PicOrderCnt::Lsb {
            log2_max_pic_order_cnt_lsb_minus4: 2,
        },
        max_num_ref_frames: 4,
        gaps_in_frame_num_value_allowed_flag: false,
        pic_width_in_mbs_minus1: 19,
        pic_height_in_map_units_minus1: 5,
        mb_adaptive_frame_field_flag: Some(true),
        direct_8x8_inference_flag: true,
        frame_cropping: Some(CropWindow {
            bottom: 3,
            ..CropWindow::default()
        }),
        vui: Some(VuiParameters {
            display: h26x::DisplayInfo {
                aspect_ratio: Some(h26x::AspectRatio::Predefined(1)),
                ..h26x::DisplayInfo::default()
            },
            timing: Some(TimingInfo {
                num_units_in_tick: 1001,
                time_scale: 60_000,
                fixed_frame_rate_flag: false,
            }),
            nal_hrd: Some(HrdParameters {
                bit_rate_scale: 0,
                cpb_size_scale: 4,
                cpbs: vec![CpbParameters {
                    bit_rate_value_minus1: 7811,
                    cpb_size_value_minus1: 3124,
                    cbr_flag: false,
                }],
                initial_cpb_removal_delay_length_minus1: 19,
                cpb_removal_delay_length_minus1: 12,
                dpb_output_delay_length_minus1: 6,
                time_offset_length: 0,
            }),
            vcl_hrd: None,
            low_delay_hrd_flag: false,
            pic_struct_present_flag: true,
            bitstream_restriction: Some(BitstreamRestriction {
                motion_vectors_over_pic_boundaries_flag: true,
                max_bytes_per_pic_denom: 0,
                max_bits_per_mb_denom: 0,
                log2_max_mv_length_horizontal: 9,
                log2_max_mv_length_vertical: 9,
                max_num_reorder_frames: 2,
                max_dec_frame_buffering: 4,
            }),
        }),
    };
    assert_eq!(sps, expected);
    assert_eq!(sps.geometry(), geometry(320, 180, 1, 1));
    assert_eq!(sps.frame_rate(), Some(30_000.0 / 1001.0));
    // The encoder was asked for 500 kbit/s and a buffer of 800 kbit.
    let hrd = expected.vui.unwrap().nal_hrd.unwrap();
    let rate = h26x::hrd_bit_rate(hrd.cpbs[0].bit_rate_value_minus1, hrd.bit_rate_scale);
    let size = h26x::hrd_cpb_size(hrd.cpbs[0].cpb_size_value_minus1, hrd.cpb_size_scale);
    assert_eq!((rate, size), (499_968, 800_000));
}

#[test]
fn sample_format_and_displayed_picture_follow_from_the_elements() {
    for (vector, format, expected) in [
        (BASELINE, (66, 30, 1, 8, 8), geometry(638, 358, 1, 1)),
        (HIGH_422, (122, 31, 2, 10, 10), geometry(1280, 720, 1, 1)),
        (CRAFTED, (100, 40, 1, 10, 9), geometry(1914, 1080, 4, 3)),
    ] {
        let sps = Sps::parse(&hex(vector)).unwrap();
        assert_eq!(
            (
                sps.profile_idc,
                sps.level_idc,
                sps.chroma_format_idc(),
                sps.bit_depth_luma(),
                sps.bit_depth_chroma(),
            ),
            format
        );
        assert_eq!(sps.geometry(), expected);
        assert_eq!(sps.colour(), None);
    }
    let baseline = Sps::parse(&hex(BASELINE)).unwrap();
    assert!(baseline.constraint_set_flag(0) && baseline.constraint_set_flag(1));
    assert!(!baseline.constraint_set_flag(2) && !baseline.constraint_set_flag(8));
}

#[test]
fn colour_comes_from_the_video_signal_type() {
    let mut sps = Sps::parse(&hex(HLG)).unwrap();
    let hlg = ColourInfo {
        primaries: 9,
        transfer: 18,
        matrix: 9,
        full_range: true,
    };
    assert_eq!(sps.colour(), Some(hlg));
    let signal = &mut sps.vui.as_mut().unwrap().display.video_signal;
    assert_eq!(
        *signal,
        Some(VideoSignal {
            video_format: VideoFormat::UNSPECIFIED,
            video_full_range_flag: true,
            colour_description: Some(ColourDescription {
                colour_primaries: 9,
                transfer_characteristics: 18,
                matrix_coefficients: 9,
            }),
        })
    );
    // Without a description the range is still known.
    signal.as_mut().unwrap().colour_description = None;
    let unspecified = ColourInfo {
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full_range: true,
    };
    assert_eq!(sps.colour(), Some(unspecified));
}

#[test]
fn an_sps_is_written_as_it_was_read() {
    for vector in [BASELINE, HIGH_422, HLG, HRD, CRAFTED] {
        let nal = hex(vector);
        let mut out = Vec::new();
        Sps::parse(&nal).unwrap().write(&mut out).unwrap();
        assert_eq!(out, nal);
    }

    // The crafted one with the rest of a VUI that has all its optional parts.
    let mut sps = Sps::parse(&hex(CRAFTED)).unwrap();
    let lists: Vec<usize> = sps
        .chroma_format
        .iter()
        .flat_map(|format| format.scaling_lists.iter().map(Vec::len))
        .collect();
    assert_eq!(lists.len(), 8);
    assert_eq!(lists.iter().filter(|&&len| len > 0).count(), 4);
    assert!(matches!(&sps.pic_order_cnt, PicOrderCnt::Cycle(_)));
    let hrd = Sps::parse(&hex(HRD)).unwrap().vui.unwrap();
    let vui = sps.vui.as_mut().unwrap();
    vui.display.aspect_ratio = Some(h26x::AspectRatio::Extended {
        width: 4660,
        height: 2331,
    });
    vui.display.overscan_appropriate = Some(true);
    vui.display.chroma_location = Some(h26x::ChromaLocation {
        top_field: 2,
        bottom_field: 3,
    });
    vui.nal_hrd = None;
    vui.vcl_hrd = hrd.nal_hrd.map(|mut hrd| {
        hrd.cpbs = vec![hrd.cpbs[0]; 32];
        hrd
    });
    vui.low_delay_hrd_flag = true;
    let mut out = Vec::new();
    sps.write(&mut out).unwrap();
    assert_eq!(Sps::parse(&out), Ok(sps));
}

#[test]
fn elements_that_have_no_syntax_are_not_written() {
    let sps = Sps::parse(&hex(HRD)).unwrap();
    let error = |change: fn(&mut Sps)| {
        let mut sps = sps.clone();
        change(&mut sps);
        sps.write(&mut Vec::new()).is_err()
    };
    assert!(error(|sps| sps.chroma_format = None));
    assert!(error(|sps| sps.profile_idc = 66));
    assert!(error(|sps| {
        sps.chroma_format.as_mut().unwrap().scaling_lists = vec![vec![]; 7];
    }));
    assert!(error(|sps| {
        let vui = sps.vui.as_mut().unwrap();
        vui.nal_hrd.as_mut().unwrap().cpbs.clear();
    }));
}

#[test]
fn a_cut_sps_keeps_its_picture_once_that_is_complete() {
    for vector in [BASELINE, HIGH_422, HLG, HRD, CRAFTED] {
        let nal = hex(vector);
        let whole = Sps::parse(&nal).unwrap();
        let mut with_picture = 0;
        for length in 1..nal.len() {
            match Sps::parse_partial(&nal[..length]) {
                Ok(partial) => {
                    assert_eq!(partial.value.geometry().coded, whole.geometry().coded);
                    // The last byte may have only the stop bit.
                    if length + 1 < nal.len() {
                        assert_eq!(partial.error, Some(Error::UnexpectedEnd));
                    }
                    with_picture += 1;
                }
                Err(error) => assert_eq!(error, Error::UnexpectedEnd),
            }
        }
        assert!(with_picture > 2);
    }
}

#[test]
fn pictures_without_a_size_are_errors() {
    let write = |change: fn(&mut Sps)| {
        let mut sps = Sps::parse(&hex(BASELINE)).unwrap();
        change(&mut sps);
        let mut out = Vec::new();
        sps.write(&mut out).unwrap();
        Sps::parse_partial(&out).map(|sps| sps.value.geometry().coded)
    };
    assert_eq!(write(|_| ()), Ok(Resolution::new(638, 358)));
    let error = Err(Error::Invalid("picture size"));
    assert_eq!(write(|sps| sps.pic_width_in_mbs_minus1 = 1 << 28), error);
    assert_eq!(
        write(|sps| sps.frame_cropping.as_mut().unwrap().left = 320),
        error
    );
    assert_eq!(
        write(|sps| sps.frame_cropping.as_mut().unwrap().top = u32::MAX - 1),
        error
    );
}

#[test]
fn other_nal_units_are_errors() {
    for nal in [&[][..], &[0x68, 0xeb, 0xe3], &[0xe7, 0x64, 0, 40]] {
        assert_eq!(
            Sps::parse_partial(nal),
            Err(Error::Invalid("H.264 SPS header"))
        );
    }
}
