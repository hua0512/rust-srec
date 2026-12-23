use bytes_util::{BitReader, BitWriter, Result};
use expgolomb::{ReadExpGolomb, WriteExpGolomb};
use media_types::{ColourInfo, SampleAspectRatio};

/// How decoded pictures are meant to be shown.
///
/// This is the start of `vui_parameters()`, up to the chroma sample locations,
/// where H.264 (E.1.1) and H.265 (E.2.1) have the same syntax.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayInfo {
    /// `aspect_ratio_idc` and what belongs to it.
    pub aspect_ratio: Option<AspectRatio>,
    /// `overscan_appropriate_flag`: whether the pictures may be shown with
    /// overscan.
    pub overscan_appropriate: Option<bool>,
    /// What the `video_signal_type_present_flag` announces.
    pub video_signal: Option<VideoSignal>,
    /// What the `chroma_loc_info_present_flag` announces.
    pub chroma_location: Option<ChromaLocation>,
}

impl DisplayInfo {
    /// Reads the fields into `self`. Those before an error stay.
    pub fn read(&mut self, reader: &mut BitReader) -> Result<()> {
        if reader.flag()? {
            self.aspect_ratio = Some(AspectRatio::read(reader)?);
        }
        if reader.flag()? {
            self.overscan_appropriate = Some(reader.flag()?);
        }
        if reader.flag()? {
            self.video_signal = Some(VideoSignal::read(reader)?);
        }
        if reader.flag()? {
            self.chroma_location = Some(ChromaLocation {
                top_field: reader.ue()?,
                bottom_field: reader.ue()?,
            });
        }
        Ok(())
    }

    /// Writes the fields.
    pub fn write(&self, writer: &mut BitWriter) {
        writer.optional(self.aspect_ratio, |writer, ratio| ratio.write(writer));
        writer.optional(self.overscan_appropriate, BitWriter::flag);
        writer.optional(self.video_signal, |writer, signal| signal.write(writer));
        writer.optional(self.chroma_location, |writer, location| {
            writer.ue(location.top_field);
            writer.ue(location.bottom_field);
        });
    }

    /// The sample aspect ratio, if it is known.
    pub fn sample_aspect_ratio(&self) -> Option<SampleAspectRatio> {
        self.aspect_ratio?.ratio()
    }

    /// The colour properties, if there are any.
    pub fn colour(&self) -> Option<ColourInfo> {
        let signal = self.video_signal?;
        let description = signal.colour_description.unwrap_or_default();
        Some(ColourInfo {
            primaries: description.colour_primaries,
            transfer: description.transfer_characteristics,
            matrix: description.matrix_coefficients,
            full_range: signal.video_full_range_flag,
        })
    }
}

/// A sample aspect ratio indicator (H.264 table E-1, H.265 table E.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AspectRatio {
    /// An `aspect_ratio_idc` other than 255. Zero is unspecified, and so are
    /// the reserved values from 17.
    Predefined(u8),
    /// `Extended_SAR`, where `sar_width` or `sar_height` may be zero when the
    /// ratio is unspecified.
    Extended {
        /// `sar_width`
        width: u16,
        /// `sar_height`
        height: u16,
    },
}

impl AspectRatio {
    /// `aspect_ratio_idc` of an explicit ratio.
    const EXTENDED_SAR: u8 = 255;

    /// The table, from `aspect_ratio_idc` 1.
    const RATIOS: [(u32, u32); 16] = [
        (1, 1),
        (12, 11),
        (10, 11),
        (16, 11),
        (40, 33),
        (24, 11),
        (20, 11),
        (32, 11),
        (80, 33),
        (18, 11),
        (15, 11),
        (64, 33),
        (160, 99),
        (4, 3),
        (3, 2),
        (2, 1),
    ];

    fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(match reader.u8(8)? {
            Self::EXTENDED_SAR => Self::Extended {
                width: reader.u16(16)?,
                height: reader.u16(16)?,
            },
            idc => Self::Predefined(idc),
        })
    }

    fn write(self, writer: &mut BitWriter) {
        match self {
            Self::Predefined(idc) => writer.bits(idc.into(), 8),
            Self::Extended { width, height } => {
                writer.bits(Self::EXTENDED_SAR.into(), 8);
                writer.bits(width.into(), 16);
                writer.bits(height.into(), 16);
            }
        }
    }

    /// The ratio, unless it is unspecified or reserved.
    pub fn ratio(self) -> Option<SampleAspectRatio> {
        let (num, den) = match self {
            Self::Predefined(idc) => *Self::RATIOS.get(usize::from(idc).checked_sub(1)?)?,
            Self::Extended { width, height } => (width.into(), height.into()),
        };
        SampleAspectRatio::new(num, den)
    }
}

/// What the source of the video was and how its samples stand for colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSignal {
    /// `video_format`
    pub video_format: VideoFormat,
    /// `video_full_range_flag`: whether black and white are at the ends of the
    /// sample range.
    pub video_full_range_flag: bool,
    /// What the `colour_description_present_flag` announces.
    pub colour_description: Option<ColourDescription>,
}

impl VideoSignal {
    fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            video_format: VideoFormat(reader.u8(3)?),
            video_full_range_flag: reader.flag()?,
            colour_description: if reader.flag()? {
                Some(ColourDescription {
                    colour_primaries: reader.u8(8)?,
                    transfer_characteristics: reader.u8(8)?,
                    matrix_coefficients: reader.u8(8)?,
                })
            } else {
                None
            },
        })
    }

    fn write(self, writer: &mut BitWriter) {
        writer.bits(self.video_format.0.into(), 3);
        writer.flag(self.video_full_range_flag);
        writer.optional(self.colour_description, |writer, description| {
            writer.bits(description.colour_primaries.into(), 8);
            writer.bits(description.transfer_characteristics.into(), 8);
            writer.bits(description.matrix_coefficients.into(), 8);
        });
    }
}

/// `video_format`: how the pictures were represented before they were coded
/// (H.264 table E-2, H.265 table E.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat(pub u8);

impl VideoFormat {
    /// Component
    pub const COMPONENT: Self = Self(0);
    /// PAL
    pub const PAL: Self = Self(1);
    /// NTSC
    pub const NTSC: Self = Self(2);
    /// SECAM
    pub const SECAM: Self = Self(3);
    /// MAC
    pub const MAC: Self = Self(4);
    /// Unspecified, which is the default.
    pub const UNSPECIFIED: Self = Self(5);
}

/// Code points of ITU-T H.273. The default is unspecified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourDescription {
    /// `colour_primaries`
    pub colour_primaries: u8,
    /// `transfer_characteristics`
    pub transfer_characteristics: u8,
    /// `matrix_coefficients`, or `matrix_coeffs` in H.265.
    pub matrix_coefficients: u8,
}

impl Default for ColourDescription {
    fn default() -> Self {
        Self {
            colour_primaries: ColourInfo::UNSPECIFIED,
            transfer_characteristics: ColourInfo::UNSPECIFIED,
            matrix_coefficients: ColourInfo::UNSPECIFIED,
        }
    }
}

/// Where chroma samples are relative to luma samples (H.264 figure E-1, H.265
/// figure E.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChromaLocation {
    /// `chroma_sample_loc_type_top_field`
    pub top_field: u32,
    /// `chroma_sample_loc_type_bottom_field`
    pub bottom_field: u32,
}
