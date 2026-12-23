use bytes_util::BitWriter;
use expgolomb::WriteExpGolomb;
use h26x::{AspectRatio, DisplayInfo, VideoFormat, VideoSignal};
use media_types::SampleAspectRatio;

use super::*;

/// x265 Main, cropped, with an explicit aspect ratio.
const MAIN: &str = "420101016000000300900000030000030078a002ac80301d796566924caf0e68080000030\
    00800000300c840";
/// x265 Main 10 with an overscan indication and an HLG colour description.
const HLG: &str = "42010102200000030090000003000003001ea0102049365959a4932bc07dc24482410000030001\
    000003000a08";
/// x265 Main 4:4:4 at 12 bits, which the range extensions define.
const RANGE_EXTENSIONS: &str = "420101040800000300980800000300005d9000501005a2294b2b349265780b4040\
    000003004000000642";
/// x265 with three sub-layers and HRD parameters.
const HRD: &str = "42010401600000030090000003000003003c0000a00a080b9f7965652b295964932bc05a020000\
    0300020000030032c049aca2001e8400186a1000f42000c357000f42000c3510";
/// Three sub-layers with different parts of `profile_tier_level`, explicit
/// scaling lists, PCM, three short-term reference picture sets of which two are
/// predicted, long-term reference pictures and an explicit aspect ratio. It ends
/// inside the VUI.
const CRAFTED: &str = "42010501600000030090000003000003005dd000016000000300900000030000030\
    03c3fa0050201696595cae579244ba7215390a9c854444454e42a7215390a9c854e42a7215390a9c854e42a72153\
    90a9c854e422222841390a9c854e42a7215390a9c854e42a7215390a9c854e42a72153908888a104e42a7215390a\
    9c854e42a7215390a9c854e42a7215390a9c854e42eef7235aaddea760b097ff891a048d801";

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
    let level = ProfileTierLevel {
        profile_idc: 1,
        compatibility_flags: 0x6000_0000,
        constraint_indicator_flags: 0x9000_0000_0000,
        level_idc: 60,
        ..ProfileTierLevel::default()
    };
    let ordering = SubLayerOrdering {
        sps_max_dec_pic_buffering_minus1: 4,
        sps_max_num_reorder_pics: 2,
        sps_max_latency_increase_plus1: 4,
    };
    let hrd_sub_layer = HrdSubLayer {
        nal_cpbs: vec![CpbParameters {
            bit_rate_value_minus1: 7811,
            cpb_size_value_minus1: 3124,
            sub_pic: None,
            cbr_flag: false,
        }],
        ..HrdSubLayer::default()
    };
    let expected = Sps {
        sps_max_sub_layers_minus1: 2,
        profile_tier_level: level,
        sub_layer_profile_tier_levels: vec![level; 2],
        chroma_format_idc: 1,
        pic_width_in_luma_samples: 320,
        pic_height_in_luma_samples: 184,
        conformance_window: Some(CropWindow {
            bottom: 2,
            ..CropWindow::default()
        }),
        log2_max_pic_order_cnt_lsb_minus4: 4,
        sub_layer_ordering: vec![ordering; 3],
        log2_diff_max_min_luma_coding_block_size: 3,
        log2_diff_max_min_luma_transform_block_size: 3,
        sample_adaptive_offset_enabled_flag: true,
        sps_temporal_mvp_enabled_flag: true,
        strong_intra_smoothing_enabled_flag: true,
        vui: Some(VuiParameters {
            display: DisplayInfo {
                aspect_ratio: Some(AspectRatio::Predefined(1)),
                video_signal: Some(VideoSignal {
                    video_format: VideoFormat::UNSPECIFIED,
                    video_full_range_flag: false,
                    colour_description: None,
                }),
                ..DisplayInfo::default()
            },
            timing: Some(TimingInfo {
                num_units_in_tick: 1,
                time_scale: 25,
                num_ticks_poc_diff_one_minus1: None,
                hrd: Some(HrdParameters {
                    sub_pic: None,
                    bit_rate_scale: 0,
                    cpb_size_scale: 4,
                    initial_cpb_removal_delay_length_minus1: 19,
                    au_cpb_removal_delay_length_minus1: 11,
                    dpb_output_delay_length_minus1: 5,
                    sub_layers: vec![
                        hrd_sub_layer.clone(),
                        hrd_sub_layer.clone(),
                        HrdSubLayer {
                            fixed_pic_rate_general_flag: true,
                            fixed_pic_rate_within_cvs_flag: true,
                            elemental_duration_in_tc_minus1: Some(0),
                            ..hrd_sub_layer
                        },
                    ],
                }),
            }),
            ..VuiParameters::default()
        }),
        ..Sps::default()
    };
    let sps = Sps::parse(&hex(HRD)).unwrap();
    assert_eq!(sps, expected);
    assert_eq!(sps.geometry(), geometry(320, 180, 1, 1));
}

#[test]
fn sample_format_and_displayed_picture_follow_from_the_elements() {
    for (vector, format, expected) in [
        (MAIN, (1, 120, 1, 8, 8), geometry(1366, 768, 4, 3)),
        (HLG, (2, 30, 1, 10, 10), geometry(128, 72, 1, 1)),
        (
            RANGE_EXTENSIONS,
            (4, 93, 3, 12, 12),
            geometry(1280, 720, 1, 1),
        ),
    ] {
        let sps = Sps::parse(&hex(vector)).unwrap();
        let general = sps.profile_tier_level;
        assert_eq!(
            (
                general.profile_idc,
                general.level_idc,
                sps.chroma_format_idc,
                sps.bit_depth_luma(),
                sps.bit_depth_chroma(),
            ),
            format
        );
        assert_eq!(sps.geometry(), expected);
    }
}

#[test]
fn colour_comes_from_the_video_signal_type() {
    let hlg = ColourInfo {
        primaries: 9,
        transfer: 18,
        matrix: 9,
        full_range: true,
    };
    assert_eq!(Sps::parse(&hex(HLG)).unwrap().colour(), Some(hlg));
}

#[test]
fn constraint_flags_depend_on_the_profile() {
    let profile = |vector| Sps::parse(&hex(vector)).unwrap().profile_tier_level;
    let main = profile(MAIN);
    assert!(main.progressive_source() && main.frame_only());
    assert!(!main.interlaced_source() && !main.non_packed());
    assert_eq!(main.range_constraints(), None);
    assert_eq!(main.inbld(), Some(false));
    // A Main stream is a Main 10 stream too.
    assert!(main.conforms_to(1) && main.conforms_to(2) && !main.conforms_to(3));

    // Which the Main 10 constraint flags are for.
    assert_eq!(main.one_picture_only(), Some(false));
    let main_only = ProfileTierLevel {
        compatibility_flags: 0x4000_0000,
        ..main
    };
    assert_eq!(main_only.one_picture_only(), None);

    let mut range = profile(RANGE_EXTENSIONS);
    let constraints = range.range_constraints().unwrap();
    assert!(constraints.max_12bit && constraints.lower_bit_rate);
    assert!(!constraints.max_10bit && !constraints.max_422chroma && !constraints.intra);
    assert_eq!(constraints.max_14bit, None);
    range.compatibility_flags |= 0x8000_0000 >> 5;
    assert_eq!(range.range_constraints().unwrap().max_14bit, Some(false));
}

#[test]
fn coding_tools_and_sub_layers_are_read() {
    let sps = Sps::parse_partial(&hex(CRAFTED)).unwrap().value;
    assert_eq!(sps.geometry(), geometry(640, 360, 4660, 2331));
    // The first sub-layer has a level only, and the second has both parts.
    let levels: Vec<_> = sps
        .sub_layer_profile_tier_levels
        .iter()
        .map(|layer| (layer.profile_idc, layer.level_idc))
        .collect();
    assert_eq!(levels.len(), 2);
    assert!(levels.iter().all(|&(profile, _)| profile == 1));
    assert!(sps.scaling_list_data.is_some());
    assert!(sps.pcm.is_some());
    assert_eq!(sps.short_term_ref_pic_sets.len(), 3);
    assert!(!sps.long_term_ref_pics.is_empty());
}

/// Bits of a 640x360 SPS up to the element that `rest` starts with.
#[derive(PartialEq, PartialOrd)]
enum Until {
    ScalingList,
    RefPicSets,
    Vui,
}

fn sps_with(until: Until, rest: impl FnOnce(&mut BitWriter)) -> Result<Partial<Sps>> {
    let mut nal = vec![0x42, 0x01];
    let mut writer = BitWriter::rbsp(&mut nal);
    // Parameter set IDs 0, one sub-layer, Main profile at level 3.1.
    writer.bits(0x01, 8);
    for bits in [0x0160_0000, 0x0090_0000, 0x0000_005d] {
        writer.bits(bits, 32);
    }
    // sps_seq_parameter_set_id, chroma_format_idc 4:2:0, 640x360, no window,
    // 8 bits.
    for value in [0, 1, 640, 360] {
        writer.ue(value);
    }
    writer.flag(false);
    writer.ue(0);
    writer.ue(0);
    // log2_max_pic_order_cnt_lsb_minus4, ordering information of the highest
    // sub-layer, coding blocks of 8 to 64 and transform blocks of 4 to 32.
    writer.ue(4);
    writer.flag(false);
    for value in [4, 2, 0, 0, 3, 0, 3, 1, 1] {
        writer.ue(value);
    }
    if until > Until::ScalingList {
        // scaling_list_enabled_flag, amp_enabled_flag,
        // sample_adaptive_offset_enabled_flag, pcm_enabled_flag
        writer.bits(0, 4);
    }
    if until > Until::RefPicSets {
        writer.ue(0);
        // long_term_ref_pics_present_flag, sps_temporal_mvp_enabled_flag,
        // strong_intra_smoothing_enabled_flag
        writer.bits(0, 3);
    }
    rest(&mut writer);
    writer.trailing_bits();
    Sps::parse_partial(&nal)
}

#[test]
fn predicted_ref_pic_sets_follow_the_equations() {
    let sps = sps_with(Until::RefPicSets, |writer| {
        writer.ue(3);
        // Two pictures before at -1 and -3, one after at 2.
        writer.ue(2);
        writer.ue(1);
        for (delta_minus1, used) in [(0, true), (1, false), (1, true)] {
            writer.ue(delta_minus1);
            writer.flag(used);
        }
        // Predicted with a delta of -1: all four are used, or kept for the
        // second one. -2, -4 and 1 follow, and -1 for the first set's picture.
        writer.flag(true);
        writer.flag(true);
        writer.ue(0);
        for flags in [
            (true, None),
            (false, Some(true)),
            (true, None),
            (true, None),
        ] {
            writer.flag(flags.0);
            if let Some(use_delta) = flags.1 {
                writer.flag(use_delta);
            }
        }
        // Predicted with a delta of 2: -2 becomes 0 and goes, -4 is dropped,
        // and the rest is after the current picture.
        writer.flag(true);
        writer.flag(false);
        writer.ue(1);
        for flags in [
            (true, None),
            (true, None),
            (false, Some(false)),
            (true, None),
            (false, Some(true)),
        ] {
            writer.flag(flags.0);
            if let Some(use_delta) = flags.1 {
                writer.flag(use_delta);
            }
        }
        writer.bits(0, 3);
        writer.bits(0, 2);
    })
    .unwrap()
    .complete()
    .unwrap();
    let sets: Vec<_> = sps
        .short_term_ref_pic_sets
        .iter()
        .map(|set| {
            let pics = |pics: &[RefPic]| -> Vec<_> {
                pics.iter()
                    .map(|pic| (pic.delta_poc, pic.used_by_curr_pic))
                    .collect()
            };
            (pics(set.negative_pics()), pics(set.positive_pics()))
        })
        .collect();
    assert_eq!(
        sets,
        [
            (vec![(-1, true), (-3, false)], vec![(2, true)]),
            (vec![(-1, true), (-2, true), (-4, false)], vec![(1, true)]),
            (vec![], vec![(1, true), (2, false), (3, true)]),
        ]
    );
}

#[test]
fn scaling_lists_refer_to_defaults_and_earlier_lists() {
    let read = |reference: u32| {
        sps_with(Until::ScalingList, |writer| {
            // scaling_list_enabled_flag, sps_scaling_list_data_present_flag
            writer.bits(3, 2);
            for size_id in 0..4 {
                for matrix_id in (0..6).step_by(if size_id == 3 { 3 } else { 1 }) {
                    if (size_id, matrix_id) == (2, 1) {
                        // Explicit: 20 for the first coefficient, then 21, 22…
                        // up to 83.
                        writer.flag(true);
                        writer.se(12);
                        (0..64).for_each(|_| writer.se(1));
                    } else {
                        writer.flag(false);
                        // The list for Cr has the values of the one for Cb.
                        writer.ue(if (size_id, matrix_id) == (2, 2) {
                            reference
                        } else {
                            0
                        });
                    }
                }
            }
            writer.bits(0, 3);
            writer.ue(0);
            writer.bits(0, 5);
        })
        .unwrap()
    };
    let sps = read(1).complete().unwrap();
    let data = sps.scaling_list_data.unwrap();
    assert_eq!(
        data.coefficients[0][5][..17],
        [[16; 16], [0; 16]].concat()[..17]
    );
    assert_eq!(data.coefficients[1][0][63], 115);
    assert_eq!(data.coefficients[3][3][63], 91);
    assert_eq!(data.coefficients[3][4], [0; 64]);
    for matrix_id in [1, 2] {
        let list = data.coefficients[2][matrix_id];
        assert_eq!((list[0], list[63]), (21, 84));
        assert_eq!(data.dc_coefficients[0][matrix_id], 20);
    }
    assert_eq!(
        data.dc_coefficients,
        [[16, 20, 20, 16, 16, 16], [16, 0, 0, 16, 0, 0]]
    );

    // There is no list three before the third.
    let partial = read(3);
    assert!(matches!(partial.error, Some(Error::Invalid(_))));
    assert_eq!(partial.value.scaling_list_data, None);
}

#[test]
fn extensions_are_read_and_unknown_ones_ignored() {
    let sps = sps_with(Until::Vui, |writer| {
        writer.flag(false);
        // sps_extension_present_flag, then all eight kinds of extensions.
        writer.flag(true);
        writer.bits(0xff, 8);
        // sps_range_extension
        writer.bits(0b1_0000_0001, 9);
        // sps_multilayer_extension
        writer.flag(true);
        // sps_3d_extension for texture, then for depth
        writer.bits(0b10, 2);
        writer.ue(3);
        writer.bits(0b0101, 4);
        writer.bits(0b01, 2);
        writer.flag(true);
        writer.ue(2);
        writer.bits(0b00011, 5);
        // sps_scc_extension with two palette entries of 8 bits for each
        // component
        writer.bits(0b11, 2);
        writer.ue(63);
        writer.ue(64);
        writer.flag(true);
        writer.ue(1);
        for value in [1, 2, 3, 4, 5, 6] {
            writer.bits(value, 8);
        }
        writer.bits(2, 2);
        writer.flag(true);
        // sps_extension_data_flag
        writer.bits(0x5a5a, 16);
    })
    .unwrap()
    .complete()
    .unwrap();
    let range = sps.range_extension.unwrap();
    assert!(range.transform_skip_rotation_enabled_flag);
    assert!(!range.transform_skip_context_enabled_flag);
    assert!(range.cabac_bypass_alignment_enabled_flag);
    assert!(
        sps.multilayer_extension
            .unwrap()
            .inter_view_mv_vert_constraint_flag
    );
    let three_d = sps.sps_3d_extension.unwrap();
    assert_eq!(three_d.iv_di_mc_enabled_flag, [true, false]);
    assert_eq!(three_d.iv_mv_scal_enabled_flag, [false, true]);
    assert_eq!(three_d.log2_ivmc_sub_pb_size_minus3, 3);
    assert!(three_d.depth_ref_enabled_flag && three_d.dbbp_enabled_flag);
    assert!(three_d.tex_mc_enabled_flag && three_d.skip_intra_enabled_flag);
    assert_eq!(three_d.log2_texmc_sub_pb_size_minus3, 2);
    let scc = sps.scc_extension.unwrap();
    let palette = scc.palette.unwrap();
    assert_eq!(palette.palette_max_predictor_size(), 127);
    assert_eq!(
        palette.sps_palette_predictor_initializers,
        [[1, 2], [3, 4], [5, 6]]
    );
    assert_eq!(scc.motion_vector_resolution_control_idc, 2);
    assert!(scc.intra_boundary_filtering_disabled_flag);
}

#[test]
fn derived_variables_follow_the_equations() {
    let sps = Sps::parse(&hex(MAIN)).unwrap();
    assert_eq!((sps.min_cb_size_y(), sps.ctb_size_y()), (8, 64));
    assert_eq!((sps.min_tb_log2_size_y(), sps.max_tb_log2_size_y()), (2, 5));
    // 1368x768 before cropping.
    assert_eq!(
        (sps.pic_width_in_ctbs_y(), sps.pic_height_in_ctbs_y()),
        (22, 12)
    );
    assert_eq!(sps.pic_size_in_min_cbs_y(), 171 * 96);
    assert_eq!(
        (sps.pic_width_in_samples_c(), sps.pic_height_in_samples_c()),
        (684, 384)
    );
    assert_eq!((sps.ctb_width_c(), sps.ctb_height_c()), (32, 32));
    // 64x64 luma and two 32x32 chroma blocks of 8 bits.
    assert_eq!(sps.raw_ctu_bits(), 64 * 64 * 12);
}

#[test]
fn a_cut_sps_keeps_its_picture_once_that_is_complete() {
    for vector in [MAIN, HLG, RANGE_EXTENSIONS, HRD, CRAFTED] {
        let nal = hex(vector);
        let whole = Sps::parse_partial(&nal).unwrap().value;
        let mut with_picture = 0;
        for length in 2..nal.len() {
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
fn an_invalid_value_after_the_picture_does_not_lose_it() {
    // log2_max_pic_order_cnt_lsb_minus4 is 30, and nothing follows it.
    let nal = hex("42010101600000030090000003000003005da00502016961f8");
    let partial = Sps::parse_partial(&nal).unwrap();
    assert_eq!(partial.value.geometry(), VideoGeometry::new(640, 360));
    assert_eq!(
        partial.error,
        Some(Error::Invalid("log2_max_pic_order_cnt_lsb_minus4"))
    );
    assert!(Sps::parse(&nal).is_err());
}

#[test]
fn other_nal_units_and_enhancement_layers_are_errors() {
    let mut nal = hex(MAIN);
    nal[1] = 1 << 3 | 1;
    let error = Err(Error::Invalid("H.265 SPS header"));
    assert_eq!(Sps::parse(&nal), error);
    nal[0] = 0x44;
    nal[1] = 1;
    assert_eq!(Sps::parse(&nal), error);
    assert_eq!(Sps::parse(&nal[..1]), Err(Error::UnexpectedEnd));
}
