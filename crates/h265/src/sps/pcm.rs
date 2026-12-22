use std::io;

use bytes_util::{BitReader, range_check};
use expgolomb::BitReaderExpGolombExt;

/// Directly part of [SPS RBSP](crate::SpsRbsp).
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    /// This value plus 1 is `PcmBitDepth_Y`, the number of bits of each luma PCM sample.
    pub pcm_sample_bit_depth_luma_minus1: u8,
    /// This value plus 1 is `PcmBitDepth_C`, the number of bits of each chroma PCM sample.
    pub pcm_sample_bit_depth_chroma_minus1: u8,
    /// This value plus 3 specifies the minimum size of coding blocks with `pcm_flag` equal to `true`.
    pub log2_min_pcm_luma_coding_block_size_minus3: u64,
    /// Specifies the difference between the maximum and minimum size of coding blocks with `pcm_flag` equal to `true`.
    pub log2_diff_max_min_pcm_luma_coding_block_size: u64,
    /// Specifies whether the loop filter process is disabled on reconstructed
    /// samples in a coding unit with `pcm_flag` equal to `true`.
    pub pcm_loop_filter_disabled_flag: bool,
}

impl Pcm {
    pub(crate) fn parse<R: io::Read>(
        bit_reader: &mut BitReader<R>,
        bit_depth_y: u8,
        bit_depth_c: u8,
        min_cb_log2_size_y: u64,
        ctb_log2_size_y: u64,
    ) -> io::Result<Self> {
        let pcm_sample_bit_depth_luma_minus1 = bit_reader.read_bits(4)? as u8;
        if pcm_sample_bit_depth_luma_minus1 + 1 > bit_depth_y {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PcmBitDepth_Y must be less than or equal to BitDepth_Y",
            ));
        }

        let pcm_sample_bit_depth_chroma_minus1 = bit_reader.read_bits(4)? as u8;
        if pcm_sample_bit_depth_chroma_minus1 + 1 > bit_depth_c {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PcmBitDepth_C must be less than or equal to BitDepth_C",
            ));
        }

        let log2_min_pcm_luma_coding_block_size_minus3 = bit_reader.read_exp_golomb()?;
        let log2_min_ipcm_cb_size_y = log2_min_pcm_luma_coding_block_size_minus3
            .checked_add(3)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "log2_min_pcm_luma_coding_block_size_minus3 overflows u64",
                )
            })?;
        range_check!(
            log2_min_ipcm_cb_size_y,
            min_cb_log2_size_y.min(5),
            ctb_log2_size_y.min(5)
        )?;

        let log2_diff_max_min_pcm_luma_coding_block_size = bit_reader.read_exp_golomb()?;
        let log2_max_ipcm_cb_size_y = log2_diff_max_min_pcm_luma_coding_block_size
            .checked_add(log2_min_ipcm_cb_size_y)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "log2_diff_max_min_pcm_luma_coding_block_size overflows u64",
                )
            })?;
        if log2_max_ipcm_cb_size_y > ctb_log2_size_y.min(5) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Log2MaxIpcmCbSizeY must be less than or equal to Min(CtbLog2SizeY, 5)",
            ));
        }

        Ok(Self {
            pcm_sample_bit_depth_luma_minus1,
            pcm_sample_bit_depth_chroma_minus1,
            log2_min_pcm_luma_coding_block_size_minus3,
            log2_diff_max_min_pcm_luma_coding_block_size,
            pcm_loop_filter_disabled_flag: bit_reader.read_bit()?,
        })
    }
}
