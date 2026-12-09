pub mod split_reason;

pub use split_reason::{
    AudioCodecInfo, DiscontinuityChange, DiscontinuityDetails, SplitReason, VideoCodecInfo,
};

/// Video resolution information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    #[inline]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

impl std::fmt::Display for Resolution {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// Pixel sample aspect ratio (`num:den`) for non-square video samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleAspectRatio {
    pub num: u32,
    pub den: u32,
}

impl SampleAspectRatio {
    /// Square pixels (`1:1`).
    pub const SQUARE: Self = Self { num: 1, den: 1 };

    /// Construct a positive sample aspect ratio (`num > 0 && den > 0`).
    #[inline]
    pub const fn new(num: u32, den: u32) -> Option<Self> {
        if num > 0 && den > 0 {
            Some(Self { num, den })
        } else {
            None
        }
    }

    /// Returns `true` when pixels are square (`num == den`).
    #[inline]
    pub const fn is_square(self) -> bool {
        self.num == self.den
    }
}

impl std::fmt::Display for SampleAspectRatio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.num, self.den)
    }
}

/// Clockwise display rotation in 90-degree increments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    /// Returns `true` when this rotation swaps horizontal and vertical axes.
    #[inline]
    pub const fn swaps_axes(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }

    /// Clockwise rotation angle in degrees (`0`, `90`, `180`, or `270`).
    #[inline]
    pub const fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    /// Snap a rotation angle in degrees to the nearest quarter-turn within `±5°`.
    ///
    /// Negative angles (for example `-90.0°` from FFmpeg display matrices) are
    /// normalized modulo 360° before matching. Non-finite values and angles far
    /// from multiples of 90° return `None`.
    pub fn from_degrees_approx(degrees: f64) -> Option<Self> {
        if !degrees.is_finite() {
            return None;
        }
        let norm = degrees.rem_euclid(360.0);
        if norm <= 5.0 || norm >= 355.0 {
            Some(Self::Deg0)
        } else if (norm - 90.0).abs() <= 5.0 {
            Some(Self::Deg90)
        } else if (norm - 180.0).abs() <= 5.0 {
            Some(Self::Deg180)
        } else if (norm - 270.0).abs() <= 5.0 {
            Some(Self::Deg270)
        } else {
            None
        }
    }
}

/// Video display geometry extracted from a container or codec bitstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoGeometry {
    /// Coded (cropped) pixel dimensions before applying SAR or rotation.
    pub coded: Resolution,
    /// Sample aspect ratio (SAR), when known.
    pub sar: Option<SampleAspectRatio>,
    /// Clockwise display rotation metadata (for example from an MP4 `tkhd` matrix).
    pub rotation: Rotation,
}

impl VideoGeometry {
    /// Construct video geometry with square pixels and no rotation.
    #[inline]
    pub const fn new(width: u32, height: u32) -> Self {
        Self {
            coded: Resolution::new(width, height),
            sar: None,
            rotation: Rotation::Deg0,
        }
    }

    /// Attach sample aspect ratio metadata.
    #[inline]
    pub const fn with_sar(mut self, sar: Option<SampleAspectRatio>) -> Self {
        self.sar = sar;
        self
    }

    /// Attach display rotation metadata.
    #[inline]
    pub const fn with_rotation(mut self, rotation: Rotation) -> Self {
        self.rotation = rotation;
        self
    }

    /// Effective display dimensions after applying SAR to coded width and then
    /// swapping axes for 90°/270° rotation (matching ISO/IEC 14496-12 `pasp` →
    /// `tkhd` and FFmpeg `autorotate` order).
    ///
    /// Returns `None` if either coded dimension is zero or scaling overflows `u32`.
    pub fn display_resolution(self) -> Option<Resolution> {
        if self.coded.width == 0 || self.coded.height == 0 {
            return None;
        }

        let display_w = match self.sar {
            Some(sar) if sar.num > 0 && sar.den > 0 && !sar.is_square() => {
                let scaled =
                    (f64::from(self.coded.width) * f64::from(sar.num) / f64::from(sar.den)).round();
                if !scaled.is_finite() || scaled < 1.0 || scaled > f64::from(u32::MAX) {
                    return None;
                }
                scaled as u32
            }
            _ => self.coded.width,
        };
        let display_h = self.coded.height;

        let (width, height) = if self.rotation.swaps_axes() {
            (display_h, display_w)
        } else {
            (display_w, display_h)
        };
        Some(Resolution::new(width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_geometry_applies_sar_before_quarter_turn_rotation() {
        let geom = VideoGeometry::new(1440, 1080)
            .with_sar(SampleAspectRatio::new(4, 3))
            .with_rotation(Rotation::Deg90);
        assert_eq!(geom.display_resolution(), Some(Resolution::new(1080, 1920)));
    }

    #[test]
    fn rotation_from_degrees_handles_negative_and_near_quarter_turns() {
        assert_eq!(Rotation::from_degrees_approx(-90.0), Some(Rotation::Deg270));
        assert_eq!(
            Rotation::from_degrees_approx(-89.97),
            Some(Rotation::Deg270)
        );
        assert_eq!(Rotation::from_degrees_approx(359.5), Some(Rotation::Deg0));
        assert_eq!(Rotation::from_degrees_approx(45.0), None);
        assert_eq!(Rotation::from_degrees_approx(f64::NAN), None);
    }
}
