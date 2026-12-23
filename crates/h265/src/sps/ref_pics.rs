use bytes_util::{BitReader, Error, Result};
use expgolomb::ReadExpGolomb;

/// A picture that later ones can refer to, by its distance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefPic {
    /// The difference in picture order count to the current picture, which is
    /// negative for a picture that is shown before it.
    pub delta_poc: i32,
    /// Whether the current picture refers to it. Otherwise only later ones do.
    pub used_by_curr_pic: bool,
}

/// The pictures that stay in the decoded picture buffer for reference
/// (7.3.7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShortTermRefPicSet {
    pics: [RefPic; Self::MAX_PICS],
    negative: u8,
    len: u8,
}

impl ShortTermRefPicSet {
    /// `MaxDpbSize` is at most 16 (A.4.2).
    const MAX_PICS: usize = 16;

    /// The pictures before the current one (`DeltaPocS0`), closest first.
    pub fn negative_pics(&self) -> &[RefPic] {
        &self.pics[..self.negative.into()]
    }

    /// The pictures after the current one (`DeltaPocS1`), closest first.
    pub fn positive_pics(&self) -> &[RefPic] {
        &self.pics[self.negative.into()..self.len.into()]
    }

    /// Reads `num_short_term_ref_pic_sets` and the sets.
    pub(super) fn read_all(reader: &mut BitReader, sets: &mut Vec<Self>) -> Result<()> {
        let count = reader.ue_max(64, "num_short_term_ref_pic_sets")?;
        sets.reserve_exact(count as usize);
        for _ in 0..count {
            let set = match sets.last() {
                // inter_ref_pic_set_prediction_flag
                Some(previous) if reader.flag()? => previous.predict(reader)?,
                _ => Self::read(reader)?,
            };
            sets.push(set);
        }
        Ok(())
    }

    /// Reads a set that is coded by itself.
    fn read(reader: &mut BitReader) -> Result<Self> {
        let negative = reader.ue()?;
        let positive = reader.ue()?;
        let mut set = Self::default();
        for (count, sign) in [(negative, -1), (positive, 1)] {
            let mut delta_poc = 0;
            for _ in 0..count {
                // delta_poc_s0_minus1 or delta_poc_s1_minus1
                delta_poc += sign * read_delta(reader, "delta_poc_minus1")?;
                set.push(RefPic {
                    delta_poc,
                    used_by_curr_pic: reader.flag()?,
                })?;
            }
        }
        Ok(set)
    }

    /// Reads a set that is predicted from the one before it (`self`), with
    /// equations 7-61 and 7-62.
    fn predict(&self, reader: &mut BitReader) -> Result<Self> {
        let negative = reader.flag()?;
        let magnitude = read_delta(reader, "abs_delta_rps_minus1")?;
        let delta_rps = if negative { -magnitude } else { magnitude };
        let mut set = Self::default();
        // The last entry stands for the picture that `self` belongs to.
        for pic in self.pics[..self.len.into()]
            .iter()
            .chain([&RefPic::default()])
        {
            let used_by_curr_pic = reader.flag()?;
            // use_delta_flag
            if used_by_curr_pic || reader.flag()? {
                let delta_poc = pic.delta_poc + delta_rps;
                if delta_poc != 0 {
                    set.push(RefPic {
                        delta_poc,
                        used_by_curr_pic,
                    })?;
                }
            }
        }
        // The equations order each half by distance.
        set.pics[..set.len.into()]
            .sort_unstable_by_key(|pic| (pic.delta_poc > 0, pic.delta_poc.unsigned_abs()));
        Ok(set)
    }

    fn push(&mut self, pic: RefPic) -> Result<()> {
        let slot = self
            .pics
            .get_mut(usize::from(self.len))
            .ok_or(Error::Invalid("short-term reference picture set"))?;
        *slot = pic;
        self.len += 1;
        self.negative += u8::from(pic.delta_poc < 0);
        Ok(())
    }
}

/// Reads a difference that is coded minus 1. It is at most 2^15, so that the sum
/// of all in the sets cannot overflow.
fn read_delta(reader: &mut BitReader, element: &'static str) -> Result<i32> {
    reader.ue_max(0x7fff, element).map(|value| value as i32 + 1)
}

/// A long-term reference picture that slices can choose by its index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongTermRefPic {
    /// `lt_ref_pic_poc_lsb_sps`
    pub poc_lsb: u16,
    /// `used_by_curr_pic_lt_sps_flag`
    pub used_by_curr_pic: bool,
}

impl LongTermRefPic {
    /// Reads `num_long_term_ref_pics_sps` and the pictures.
    pub(super) fn read_all(
        reader: &mut BitReader,
        poc_lsb_bits: u32,
        pics: &mut Vec<Self>,
    ) -> Result<()> {
        for _ in 0..reader.ue_max(32, "num_long_term_ref_pics_sps")? {
            pics.push(Self {
                poc_lsb: reader.u16(poc_lsb_bits)?,
                used_by_curr_pic: reader.flag()?,
            });
        }
        Ok(())
    }
}
