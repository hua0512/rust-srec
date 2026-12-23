use bytes_util::{BitReader, Partial, Result};
use media_types::{ColourInfo, VideoGeometry};

/// A sequence header (5.5.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SequenceHeader {
    /// `seq_profile`: 0 for Main, 1 for High and 2 for Professional.
    pub seq_profile: u8,
    /// `still_picture`: whether the stream has a single frame.
    pub still_picture: bool,
    /// `reduced_still_picture_header`: whether the elements that a still picture
    /// does not need are left out.
    pub reduced_still_picture_header: bool,
    /// Timing information.
    pub timing_info: Option<TimingInfo>,
    /// Decoder model information.
    pub decoder_model_info: Option<DecoderModelInfo>,
    /// The operating points, of which there is at least one.
    pub operating_points: Vec<OperatingPoint>,
    /// The largest frame width.
    pub max_frame_width: u32,
    /// The largest frame height.
    pub max_frame_height: u32,
    /// The size of frame IDs, if frames have them.
    pub frame_ids: Option<FrameIds>,
    /// `use_128x128_superblock`
    pub use_128x128_superblock: bool,
    /// `enable_filter_intra`
    pub enable_filter_intra: bool,
    /// `enable_intra_edge_filter`
    pub enable_intra_edge_filter: bool,
    /// `enable_interintra_compound`
    pub enable_interintra_compound: bool,
    /// `enable_masked_compound`
    pub enable_masked_compound: bool,
    /// `enable_warped_motion`
    pub enable_warped_motion: bool,
    /// `enable_dual_filter`
    pub enable_dual_filter: bool,
    /// `enable_order_hint`
    pub enable_order_hint: bool,
    /// `enable_jnt_comp`
    pub enable_jnt_comp: bool,
    /// `enable_ref_frame_mvs`
    pub enable_ref_frame_mvs: bool,
    /// `seq_force_screen_content_tools`, or
    /// [`SELECT_PER_FRAME`](Self::SELECT_PER_FRAME).
    pub seq_force_screen_content_tools: u8,
    /// `seq_force_integer_mv`, or [`SELECT_PER_FRAME`](Self::SELECT_PER_FRAME).
    pub seq_force_integer_mv: u8,
    /// `OrderHintBits`, 0 to 8.
    pub order_hint_bits: u8,
    /// `enable_superres`
    pub enable_superres: bool,
    /// `enable_cdef`
    pub enable_cdef: bool,
    /// `enable_restoration`
    pub enable_restoration: bool,
    /// The sample format and the colours.
    pub color_config: ColorConfig,
    /// `film_grain_params_present`
    pub film_grain_params_present: bool,
}

/// `timing_info()` (5.5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingInfo {
    /// `num_units_in_display_tick`
    pub num_units_in_display_tick: u32,
    /// `time_scale`: time units in a second.
    pub time_scale: u32,
    /// `num_ticks_per_picture_minus_1` plus one, if all frames have the same
    /// distance.
    pub num_ticks_per_picture: Option<u64>,
}

/// `decoder_model_info()` (5.5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecoderModelInfo {
    /// `buffer_delay_length_minus_1` plus one, 1 to 32.
    pub buffer_delay_length: u8,
    /// `num_units_in_decoding_tick`
    pub num_units_in_decoding_tick: u32,
    /// `buffer_removal_time_length_minus_1` plus one, 1 to 32.
    pub buffer_removal_time_length: u8,
    /// `frame_presentation_time_length_minus_1` plus one, 1 to 32.
    pub frame_presentation_time_length: u8,
}

/// The layers that a decoder can choose, and what decoding them needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OperatingPoint {
    /// `operating_point_idc`: the temporal layers in the lower eight bits and
    /// the spatial ones above them, or 0 for all layers.
    pub idc: u16,
    /// `seq_level_idx`: four times the major level number less two, plus the
    /// minor one.
    pub seq_level_idx: u8,
    /// `seq_tier`: whether the operating point uses the High tier.
    pub seq_tier: bool,
    /// Parameters of the decoder model.
    pub operating_parameters_info: Option<OperatingParametersInfo>,
    /// `initial_display_delay_minus_1` plus one, in frames.
    pub initial_display_delay: Option<u8>,
}

/// `operating_parameters_info()` (5.5.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatingParametersInfo {
    /// `decoder_buffer_delay`
    pub decoder_buffer_delay: u32,
    /// `encoder_buffer_delay`
    pub encoder_buffer_delay: u32,
    /// `low_delay_mode_flag`
    pub low_delay_mode_flag: bool,
}

/// How many bits frame IDs have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameIds {
    /// `delta_frame_id_length_minus_2` plus two.
    pub delta_frame_id_length: u8,
    /// `additional_frame_id_length_minus_1` plus one: how many bits a frame ID
    /// has more than a delta.
    pub additional_frame_id_length: u8,
}

/// `color_config()` (5.5.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColorConfig {
    /// `BitDepth`: 8, 10 or 12.
    pub bit_depth: u8,
    /// `mono_chrome`
    pub mono_chrome: bool,
    /// The colours, which AV1 names `color_primaries`,
    /// `transfer_characteristics`, `matrix_coefficients` and `color_range`.
    pub colour: ColourInfo,
    /// `subsampling_x`: whether chroma has half of the width.
    pub subsampling_x: bool,
    /// `subsampling_y`: whether chroma has half of the height.
    pub subsampling_y: bool,
    /// `chroma_sample_position`: 0 when it is unknown, 1 when chroma samples are
    /// between two rows of luma samples and 2 when they are at a luma sample.
    pub chroma_sample_position: u8,
    /// `separate_uv_delta_q`
    pub separate_uv_delta_q: bool,
}

impl SequenceHeader {
    /// `SELECT_SCREEN_CONTENT_TOOLS` and `SELECT_INTEGER_MV`: each frame has a
    /// flag of its own.
    pub const SELECT_PER_FRAME: u8 = 2;

    /// Reads the payload of a sequence header unit.
    pub fn parse(payload: &[u8]) -> Result<Self> {
        Self::parse_partial(payload)?.complete()
    }

    /// Reads a header like [`parse`](Self::parse). An error after the frame size
    /// keeps what comes before it.
    pub fn parse_partial(payload: &[u8]) -> Result<Partial<Self>> {
        let mut reader = BitReader::new(payload);
        let mut header = Self::default();
        header.read_operating_points(&mut reader)?;
        header.read_frame_size(&mut reader)?;
        Ok(Partial::read(header, |header| {
            header.read_coding_tools(&mut reader)?;
            header.color_config = ColorConfig::read(&mut reader, header.seq_profile)?;
            header.film_grain_params_present = reader.flag()?;
            Ok(())
        }))
    }

    /// Reads everything before the frame size.
    fn read_operating_points(&mut self, reader: &mut BitReader) -> Result<()> {
        self.seq_profile = reader.u8(3)?;
        self.still_picture = reader.flag()?;
        self.reduced_still_picture_header = reader.flag()?;
        if self.reduced_still_picture_header {
            self.operating_points.push(OperatingPoint {
                seq_level_idx: reader.u8(5)?,
                ..OperatingPoint::default()
            });
            return Ok(());
        }
        // timing_info_present_flag
        if reader.flag()? {
            self.timing_info = Some(TimingInfo::read(reader)?);
            // decoder_model_info_present_flag
            if reader.flag()? {
                self.decoder_model_info = Some(DecoderModelInfo::read(reader)?);
            }
        }
        let initial_display_delay_present = reader.flag()?;
        // operating_points_cnt_minus_1
        for _ in 0..=reader.u8(5)? {
            self.operating_points.push(OperatingPoint::read(
                reader,
                self.decoder_model_info,
                initial_display_delay_present,
            )?);
        }
        Ok(())
    }

    fn read_frame_size(&mut self, reader: &mut BitReader) -> Result<()> {
        let width_bits = reader.bits(4)? + 1;
        let height_bits = reader.bits(4)? + 1;
        self.max_frame_width = reader.bits(width_bits)? + 1;
        self.max_frame_height = reader.bits(height_bits)? + 1;
        Ok(())
    }

    /// Reads from `frame_id_numbers_present_flag` to `enable_restoration`.
    fn read_coding_tools(&mut self, reader: &mut BitReader) -> Result<()> {
        let reduced = self.reduced_still_picture_header;
        // frame_id_numbers_present_flag
        if !reduced && reader.flag()? {
            self.frame_ids = Some(FrameIds {
                delta_frame_id_length: reader.u8(4)? + 2,
                additional_frame_id_length: reader.u8(3)? + 1,
            });
        }
        self.use_128x128_superblock = reader.flag()?;
        self.enable_filter_intra = reader.flag()?;
        self.enable_intra_edge_filter = reader.flag()?;
        self.seq_force_screen_content_tools = Self::SELECT_PER_FRAME;
        self.seq_force_integer_mv = Self::SELECT_PER_FRAME;
        if !reduced {
            self.enable_interintra_compound = reader.flag()?;
            self.enable_masked_compound = reader.flag()?;
            self.enable_warped_motion = reader.flag()?;
            self.enable_dual_filter = reader.flag()?;
            self.enable_order_hint = reader.flag()?;
            if self.enable_order_hint {
                self.enable_jnt_comp = reader.flag()?;
                self.enable_ref_frame_mvs = reader.flag()?;
            }
            // seq_choose_screen_content_tools
            if !reader.flag()? {
                self.seq_force_screen_content_tools = reader.u8(1)?;
            }
            // seq_choose_integer_mv
            if self.seq_force_screen_content_tools > 0 && !reader.flag()? {
                self.seq_force_integer_mv = reader.u8(1)?;
            }
            if self.enable_order_hint {
                self.order_hint_bits = reader.u8(3)? + 1;
            }
        }
        self.enable_superres = reader.flag()?;
        self.enable_cdef = reader.flag()?;
        self.enable_restoration = reader.flag()?;
        Ok(())
    }

    /// The largest frame size.
    ///
    /// AV1 has no sample aspect ratio. A frame can ask to be rendered at another
    /// size, which only its own header tells.
    pub fn geometry(&self) -> VideoGeometry {
        VideoGeometry::new(self.max_frame_width, self.max_frame_height)
    }
}

impl TimingInfo {
    fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            num_units_in_display_tick: reader.bits(32)?,
            time_scale: reader.bits(32)?,
            // equal_picture_interval
            num_ticks_per_picture: if reader.flag()? {
                Some(u64::from(read_uvlc(reader)?) + 1)
            } else {
                None
            },
        })
    }
}

impl DecoderModelInfo {
    fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            buffer_delay_length: reader.u8(5)? + 1,
            num_units_in_decoding_tick: reader.bits(32)?,
            buffer_removal_time_length: reader.u8(5)? + 1,
            frame_presentation_time_length: reader.u8(5)? + 1,
        })
    }
}

impl OperatingPoint {
    fn read(
        reader: &mut BitReader,
        decoder_model: Option<DecoderModelInfo>,
        initial_display_delay_present: bool,
    ) -> Result<Self> {
        let idc = reader.u16(12)?;
        let seq_level_idx = reader.u8(5)?;
        let seq_tier = seq_level_idx > 7 && reader.flag()?;
        let mut point = Self {
            idc,
            seq_level_idx,
            seq_tier,
            ..Self::default()
        };
        if let Some(model) = decoder_model
            // decoder_model_present_for_this_op
            && reader.flag()?
        {
            let bits = model.buffer_delay_length.into();
            point.operating_parameters_info = Some(OperatingParametersInfo {
                decoder_buffer_delay: reader.bits(bits)?,
                encoder_buffer_delay: reader.bits(bits)?,
                low_delay_mode_flag: reader.flag()?,
            });
        }
        // initial_display_delay_present_for_this_op
        if initial_display_delay_present && reader.flag()? {
            point.initial_display_delay = Some(reader.u8(4)? + 1);
        }
        Ok(point)
    }
}

impl ColorConfig {
    fn read(reader: &mut BitReader, seq_profile: u8) -> Result<Self> {
        /// `CP_BT_709`, `TC_SRGB` and `MC_IDENTITY`.
        const SRGB: [u8; 3] = [1, 13, 0];

        // high_bitdepth, then twelve_bit
        let bit_depth = match reader.flag()? {
            true if seq_profile == 2 && reader.flag()? => 12,
            true => 10,
            false => 8,
        };
        let mono_chrome = seq_profile != 1 && reader.flag()?;
        // color_description_present_flag
        let [primaries, transfer, matrix] = if reader.flag()? {
            [reader.u8(8)?, reader.u8(8)?, reader.u8(8)?]
        } else {
            [ColourInfo::UNSPECIFIED; 3]
        };
        let is_srgb = !mono_chrome && [primaries, transfer, matrix] == SRGB;
        // color_range, which sRGB implies.
        let full_range = is_srgb || reader.flag()?;
        let (subsampling_x, subsampling_y) = match seq_profile {
            _ if mono_chrome => (true, true),
            _ if is_srgb => (false, false),
            0 => (true, true),
            1 => (false, false),
            _ if bit_depth == 12 => {
                let subsampling_x = reader.flag()?;
                (subsampling_x, subsampling_x && reader.flag()?)
            }
            _ => (true, false),
        };
        let mut config = Self {
            bit_depth,
            mono_chrome,
            colour: ColourInfo {
                primaries,
                transfer,
                matrix,
                full_range,
            },
            subsampling_x,
            subsampling_y,
            ..Self::default()
        };
        if !mono_chrome {
            if subsampling_x && subsampling_y {
                config.chroma_sample_position = reader.u8(2)?;
            }
            config.separate_uv_delta_q = reader.flag()?;
        }
        Ok(config)
    }

    /// `NumPlanes`
    pub const fn num_planes(&self) -> u8 {
        if self.mono_chrome { 1 } else { 3 }
    }
}

/// `uvlc()` (4.10.3), which has no value bits after 32 or more zeros.
fn read_uvlc(reader: &mut BitReader) -> Result<u32> {
    let leading_zeros = reader.leading_zeros(u32::MAX)?;
    if leading_zeros >= 32 {
        return Ok(u32::MAX);
    }
    Ok((1 << leading_zeros) - 1 + reader.bits(leading_zeros)?)
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use bytes_util::{BitWriter, Error};

    use super::*;

    /// libaom at 3840x2160, level 5.1.
    const MAIN: &[u8] = b"\x00\x00\x00\x6a\xef\xbf\xe1\xbc\x02\x19\x90\x10\x10\x10\x40";

    fn main_header() -> SequenceHeader {
        SequenceHeader {
            operating_points: vec![OperatingPoint {
                seq_level_idx: 13,
                ..OperatingPoint::default()
            }],
            max_frame_width: 3840,
            max_frame_height: 2160,
            enable_order_hint: true,
            seq_force_integer_mv: SequenceHeader::SELECT_PER_FRAME,
            order_hint_bits: 7,
            enable_cdef: true,
            enable_restoration: true,
            color_config: ColorConfig {
                bit_depth: 8,
                colour: ColourInfo {
                    primaries: 1,
                    transfer: 1,
                    matrix: 1,
                    full_range: false,
                },
                subsampling_x: true,
                subsampling_y: true,
                ..ColorConfig::default()
            },
            ..SequenceHeader::default()
        }
    }

    #[test]
    fn a_header_of_an_encoder_is_read() {
        let header = SequenceHeader::parse(MAIN).unwrap();
        assert_eq!(header, main_header());
        assert_eq!(header.geometry(), VideoGeometry::new(3840, 2160));
        assert_eq!(header.color_config.num_planes(), 3);
    }

    #[test]
    fn a_shortened_header_keeps_the_frame_size() {
        for length in 0..MAIN.len() - 1 {
            match SequenceHeader::parse_partial(&MAIN[..length]) {
                // The size ends with the eighth byte.
                Ok(partial) => {
                    assert!(length >= 8);
                    assert_eq!(partial.error, Some(Error::UnexpectedEnd));
                    let geometry = partial.value.geometry();
                    assert_eq!(geometry, VideoGeometry::new(3840, 2160));
                    assert_eq!(partial.value.color_config.colour, ColourInfo::default());
                }
                Err(error) => {
                    assert!(length < 8);
                    assert_eq!(error, Error::UnexpectedEnd);
                }
            }
        }
    }

    /// Writes fields as pairs of a value and a number of bits.
    fn header(fields: &[(u32, u32)]) -> SequenceHeader {
        let mut payload = Vec::new();
        let mut writer = BitWriter::new(&mut payload);
        for &(value, bits) in fields {
            writer.bits(value, bits);
        }
        writer.trailing_bits();
        SequenceHeader::parse(&payload).unwrap()
    }

    #[test]
    fn timing_and_operating_points_are_read() {
        let read = header(&[
            // Profile 0, not a still picture.
            (0, 5),
            // Timing: 1001 units of 30000 in a second, one tick per picture.
            (1, 1),
            (1001, 32),
            (30_000, 32),
            (0b11, 2),
            // Decoder model with delays of 10 bits.
            (1, 1),
            (9, 5),
            (1001, 32),
            (19, 5),
            (31, 5),
            // Display delays, and two operating points.
            (1, 1),
            (1, 5),
            (0x301, 12),
            (8, 5),
            (0b11, 2),
            (700, 10),
            (300, 10),
            (0b11, 2),
            (9, 4),
            (0x101, 12),
            (5, 5),
            (0b00, 2),
            // 64x64, frame IDs, and no coding tools but forced integer motion
            // vectors.
            (5, 4),
            (5, 4),
            (63, 6),
            (63, 6),
            (1, 1),
            (12, 4),
            (2, 3),
            (0b000, 3),
            (0b00000, 5),
            (0b0101, 4),
            (0b000, 3),
            // 10 bits, no colour description, position 2, separate deltas and
            // film grain.
            (0b1000, 4),
            (0b1011, 4),
        ]);
        assert_eq!(
            read.timing_info,
            Some(TimingInfo {
                num_units_in_display_tick: 1001,
                time_scale: 30_000,
                num_ticks_per_picture: Some(1),
            })
        );
        assert_eq!(
            read.decoder_model_info,
            Some(DecoderModelInfo {
                buffer_delay_length: 10,
                num_units_in_decoding_tick: 1001,
                buffer_removal_time_length: 20,
                frame_presentation_time_length: 32,
            })
        );
        let first = OperatingPoint {
            idc: 0x301,
            seq_level_idx: 8,
            seq_tier: true,
            operating_parameters_info: Some(OperatingParametersInfo {
                decoder_buffer_delay: 700,
                encoder_buffer_delay: 300,
                low_delay_mode_flag: true,
            }),
            initial_display_delay: Some(10),
        };
        let second = OperatingPoint {
            idc: 0x101,
            seq_level_idx: 5,
            ..OperatingPoint::default()
        };
        assert_eq!(read.operating_points, [first, second]);
        assert_eq!(read.geometry(), VideoGeometry::new(64, 64));
        assert_eq!(
            read.frame_ids,
            Some(FrameIds {
                delta_frame_id_length: 14,
                additional_frame_id_length: 3,
            })
        );
        assert_eq!(
            (
                read.seq_force_screen_content_tools,
                read.seq_force_integer_mv
            ),
            (1, 1)
        );
        assert_eq!(read.color_config.bit_depth, 10);
        assert_eq!(read.color_config.chroma_sample_position, 2);
        assert!(read.color_config.separate_uv_delta_q && read.film_grain_params_present);
    }

    #[test]
    fn sample_formats_depend_on_the_profile() {
        /// A reduced still picture header of 64x64 up to its colours.
        const fn start(seq_profile: u32) -> [(u32, u32); 7] {
            [
                (seq_profile, 3),
                (0b11, 2),
                (4, 5),
                (0x55, 8),
                (63, 6),
                (63, 6),
                (0, 6),
            ]
        }
        const SRGB: [(u32, u32); 2] = [(1, 1), (0x01_0d_00, 24)];
        // The fields after high_bitdepth, then the bit depth, monochrome, the
        // subsampling and the range.
        for (seq_profile, fields, expected) in [
            // twelve_bit, mono_chrome, no description, color_range,
            // subsampling_x and subsampling_y, then chroma_sample_position.
            (
                2,
                &[(1, 1), (0b1000, 4), (0b11, 2), (1, 2)][..],
                (12, false, (true, true), false),
            ),
            (
                2,
                &[(1, 1), (0b1001, 4), (0b10, 2)],
                (12, false, (true, false), true),
            ),
            (
                2,
                &[(1, 1), (0b1000, 4), (0b0, 1)],
                (12, false, (false, false), false),
            ),
            (2, &[(0, 1), (0b000, 3)], (8, false, (true, false), false)),
            (0, &[(0, 1), (0b101, 3)], (8, true, (true, true), true)),
            (
                1,
                &[(0, 1), SRGB[0], SRGB[1]],
                (8, false, (false, false), true),
            ),
            (1, &[(1, 1), (0b00, 2)], (10, false, (false, false), false)),
        ] {
            let mut header_fields = start(seq_profile).to_vec();
            header_fields.extend_from_slice(fields);
            let monochrome = expected.1;
            // separate_uv_delta_q, unless it is monochrome, and film grain.
            header_fields.push(if monochrome { (1, 1) } else { (0b01, 2) });
            let read = header(&header_fields);
            let config = read.color_config;
            assert_eq!(
                (
                    config.bit_depth,
                    config.mono_chrome,
                    (config.subsampling_x, config.subsampling_y),
                    config.colour.full_range,
                ),
                expected
            );
            assert!(read.still_picture && read.film_grain_params_present);
            assert_eq!(read.operating_points[0].seq_level_idx, 4);
        }
    }

    #[test]
    fn uvlc_has_no_value_bits_after_32_zeros() {
        // 32 zeros and a one. Then two zeros, a one and two value bits.
        let mut reader = BitReader::new(&[0, 0, 0, 0, 0b1001_1101]);
        assert_eq!(read_uvlc(&mut reader), Ok(u32::MAX));
        assert_eq!(read_uvlc(&mut reader), Ok(6));
        assert_eq!(reader.bits(2), Ok(1));
    }
}
