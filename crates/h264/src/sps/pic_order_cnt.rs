use bytes_util::{BitReader, BitWriter, Error, Result};
use expgolomb::{ReadExpGolomb, WriteExpGolomb};

/// How the output order of pictures is coded (`pic_order_cnt_type`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PicOrderCnt {
    /// Type 0: the slices have the low bits of the picture order count.
    Lsb {
        /// `log2_max_pic_order_cnt_lsb_minus4`, 0 to 12.
        log2_max_pic_order_cnt_lsb_minus4: u32,
    },
    /// Type 1: the slices have offsets to a cycle that the SPS defines.
    Cycle(PicOrderCntType1),
    /// Type 2: the output order is the decoding order.
    DecodingOrder,
}

/// The elements for `pic_order_cnt_type` 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicOrderCntType1 {
    /// `delta_pic_order_always_zero_flag`
    pub delta_pic_order_always_zero_flag: bool,
    /// `offset_for_non_ref_pic`
    pub offset_for_non_ref_pic: i32,
    /// `offset_for_top_to_bottom_field`
    pub offset_for_top_to_bottom_field: i32,
    /// `offset_for_ref_frame` for each frame in the cycle, 255 at most.
    pub offset_for_ref_frame: Vec<i32>,
}

impl PicOrderCnt {
    pub(super) fn read(reader: &mut BitReader) -> Result<Self> {
        Ok(match reader.ue_max(2, "pic_order_cnt_type")? {
            0 => Self::Lsb {
                log2_max_pic_order_cnt_lsb_minus4: reader.ue()?,
            },
            1 => Self::Cycle(PicOrderCntType1 {
                delta_pic_order_always_zero_flag: reader.flag()?,
                offset_for_non_ref_pic: reader.se()?,
                offset_for_top_to_bottom_field: reader.se()?,
                offset_for_ref_frame: {
                    let count = reader.ue_max(255, "num_ref_frames_in_pic_order_cnt_cycle")?;
                    (0..count).map(|_| reader.se()).collect::<Result<_>>()?
                },
            }),
            _ => Self::DecodingOrder,
        })
    }

    pub(super) fn write(&self, writer: &mut BitWriter) -> Result<()> {
        match self {
            Self::Lsb {
                log2_max_pic_order_cnt_lsb_minus4,
            } => {
                writer.ue(0);
                writer.ue(*log2_max_pic_order_cnt_lsb_minus4);
            }
            Self::Cycle(cycle) => {
                writer.ue(1);
                writer.flag(cycle.delta_pic_order_always_zero_flag);
                writer.se(cycle.offset_for_non_ref_pic);
                writer.se(cycle.offset_for_top_to_bottom_field);
                let count = u8::try_from(cycle.offset_for_ref_frame.len())
                    .map_err(|_| Error::Invalid("num_ref_frames_in_pic_order_cnt_cycle"))?;
                writer.ue(count.into());
                cycle
                    .offset_for_ref_frame
                    .iter()
                    .for_each(|&offset| writer.se(offset));
            }
            Self::DecodingOrder => writer.ue(2),
        }
        Ok(())
    }
}
