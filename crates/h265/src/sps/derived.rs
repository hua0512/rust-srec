//! Variables that the semantics derive from the elements of an SPS (7.4.3.2.1).

use super::Sps;

impl Sps {
    /// `ChromaArrayType`: the chroma format that the decoding process uses.
    pub const fn chroma_array_type(&self) -> u8 {
        if self.separate_colour_plane_flag {
            0
        } else {
            self.chroma_format_idc
        }
    }

    /// `SubWidthC`: luma samples in a row for each chroma sample.
    pub const fn sub_width_c(&self) -> u32 {
        self.crop_units().0
    }

    /// `SubHeightC`: luma samples in a column for each chroma sample.
    pub const fn sub_height_c(&self) -> u32 {
        self.crop_units().1
    }

    /// `BitDepthY`: bits per luma sample.
    pub const fn bit_depth_luma(&self) -> u8 {
        8 + self.bit_depth_luma_minus8
    }

    /// `BitDepthC`: bits per chroma sample.
    pub const fn bit_depth_chroma(&self) -> u8 {
        8 + self.bit_depth_chroma_minus8
    }

    /// `QpBdOffsetY`
    pub const fn qp_bd_offset_y(&self) -> u8 {
        6 * self.bit_depth_luma_minus8
    }

    /// `QpBdOffsetC`
    pub const fn qp_bd_offset_c(&self) -> u8 {
        6 * self.bit_depth_chroma_minus8
    }

    /// `MaxPicOrderCntLsb`
    pub const fn max_pic_order_cnt_lsb(&self) -> u32 {
        1 << (self.log2_max_pic_order_cnt_lsb_minus4 + 4)
    }

    /// `MinCbLog2SizeY`
    pub const fn min_cb_log2_size_y(&self) -> u8 {
        self.log2_min_luma_coding_block_size_minus3 + 3
    }

    /// `CtbLog2SizeY`
    pub const fn ctb_log2_size_y(&self) -> u8 {
        self.min_cb_log2_size_y() + self.log2_diff_max_min_luma_coding_block_size
    }

    /// `MinCbSizeY`: the size of the smallest coding block.
    pub const fn min_cb_size_y(&self) -> u32 {
        1 << self.min_cb_log2_size_y()
    }

    /// `CtbSizeY`: the size of a coding tree block.
    pub const fn ctb_size_y(&self) -> u32 {
        1 << self.ctb_log2_size_y()
    }

    /// `PicWidthInMinCbsY`
    pub const fn pic_width_in_min_cbs_y(&self) -> u32 {
        self.pic_width_in_luma_samples / self.min_cb_size_y()
    }

    /// `PicWidthInCtbsY`
    pub const fn pic_width_in_ctbs_y(&self) -> u32 {
        self.pic_width_in_luma_samples.div_ceil(self.ctb_size_y())
    }

    /// `PicHeightInMinCbsY`
    pub const fn pic_height_in_min_cbs_y(&self) -> u32 {
        self.pic_height_in_luma_samples / self.min_cb_size_y()
    }

    /// `PicHeightInCtbsY`
    pub const fn pic_height_in_ctbs_y(&self) -> u32 {
        self.pic_height_in_luma_samples.div_ceil(self.ctb_size_y())
    }

    /// `PicSizeInMinCbsY`
    pub const fn pic_size_in_min_cbs_y(&self) -> u64 {
        self.pic_width_in_min_cbs_y() as u64 * self.pic_height_in_min_cbs_y() as u64
    }

    /// `PicSizeInCtbsY`
    pub const fn pic_size_in_ctbs_y(&self) -> u64 {
        self.pic_width_in_ctbs_y() as u64 * self.pic_height_in_ctbs_y() as u64
    }

    /// `PicSizeInSamplesY`
    pub const fn pic_size_in_samples_y(&self) -> u64 {
        self.pic_width_in_luma_samples as u64 * self.pic_height_in_luma_samples as u64
    }

    /// `PicWidthInSamplesC`
    pub const fn pic_width_in_samples_c(&self) -> u32 {
        self.pic_width_in_luma_samples / self.sub_width_c()
    }

    /// `PicHeightInSamplesC`
    pub const fn pic_height_in_samples_c(&self) -> u32 {
        self.pic_height_in_luma_samples / self.sub_height_c()
    }

    /// `CtbWidthC`, which is 0 without chroma arrays.
    pub const fn ctb_width_c(&self) -> u32 {
        if self.chroma_array_type() == 0 {
            0
        } else {
            self.ctb_size_y() / self.sub_width_c()
        }
    }

    /// `CtbHeightC`, which is 0 without chroma arrays.
    pub const fn ctb_height_c(&self) -> u32 {
        if self.chroma_array_type() == 0 {
            0
        } else {
            self.ctb_size_y() / self.sub_height_c()
        }
    }

    /// `MinTbLog2SizeY`
    pub const fn min_tb_log2_size_y(&self) -> u8 {
        self.log2_min_luma_transform_block_size_minus2 + 2
    }

    /// `MaxTbLog2SizeY`
    pub const fn max_tb_log2_size_y(&self) -> u8 {
        self.min_tb_log2_size_y() + self.log2_diff_max_min_luma_transform_block_size
    }

    /// `RawCtuBits`: the size of a coding tree unit without compression
    /// (equation A-1).
    pub const fn raw_ctu_bits(&self) -> u32 {
        self.ctb_size_y() * self.ctb_size_y() * self.bit_depth_luma() as u32
            + 2 * self.ctb_width_c() * self.ctb_height_c() * self.bit_depth_chroma() as u32
    }
}
