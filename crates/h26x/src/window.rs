use bytes_util::{BitReader, BitWriter, Error, Result};
use expgolomb::{ReadExpGolomb, WriteExpGolomb};
use media_types::Resolution;

/// How far a window is inside the picture on each side, in units that depend on
/// the chroma format and, for H.264, on field coding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CropWindow {
    /// Offset of the left edge.
    pub left: u32,
    /// Offset of the right edge.
    pub right: u32,
    /// Offset of the top edge.
    pub top: u32,
    /// Offset of the bottom edge.
    pub bottom: u32,
}

impl CropWindow {
    /// Reads the four offsets, which are in the same order everywhere.
    pub fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(Self {
            left: reader.ue()?,
            right: reader.ue()?,
            top: reader.ue()?,
            bottom: reader.ue()?,
        })
    }

    /// Writes the four offsets.
    pub fn write(self, writer: &mut BitWriter) {
        for offset in [self.left, self.right, self.top, self.bottom] {
            writer.ue(offset);
        }
    }

    /// The size of the window in a picture of `size`, where an offset of 1 is
    /// `units` samples wide and high. It is zero on an axis when the offsets
    /// leave nothing.
    pub fn apply(self, size: Resolution, units: (u32, u32)) -> Resolution {
        let inside = |size: u32, first: u32, second: u32, unit: u32| {
            let cropped = (u64::from(first) + u64::from(second)) * u64::from(unit);
            // No larger than `size`.
            u64::from(size).saturating_sub(cropped) as u32
        };
        Resolution::new(
            inside(size.width, self.left, self.right, units.0),
            inside(size.height, self.top, self.bottom, units.1),
        )
    }

    /// Reads the window of a parameter set, which a flag precedes. It has to
    /// leave part of the picture.
    pub fn read_optional(
        reader: &mut BitReader,
        size: Resolution,
        units: (u32, u32),
    ) -> Result<Option<Self>> {
        let window = if reader.flag()? {
            Some(Self::read(reader)?)
        } else {
            None
        };
        let inside = window.unwrap_or_default().apply(size, units);
        if inside.width == 0 || inside.height == 0 {
            return Err(Error::Invalid("picture size"));
        }
        Ok(window)
    }
}

/// `SubWidthC` and `SubHeightC` for a `chroma_format_idc` (H.264 table 6-1,
/// H.265 table 6-1, H.266 table 2). Monochrome counts luma samples.
pub const fn chroma_subsampling(chroma_format_idc: u8) -> (u32, u32) {
    match chroma_format_idc {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    }
}
