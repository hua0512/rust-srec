use bytes_util::{BitReader, Error, Result};
use expgolomb::ReadExpGolomb;

/// The quantization matrices of `scaling_list_data` (7.3.4).
///
/// Lists that refer to another one or to the default have its values. The index
/// `matrixId` is 0 to 2 for the intra prediction of Y, Cb and Cr, then 3 to 5
/// for inter prediction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalingListData {
    /// `ScalingList[ sizeId ][ matrixId ]`, in the order of the up-right diagonal
    /// scan. The 4x4 lists (`sizeId` 0) have 16 coefficients and the others are
    /// zero.
    ///
    /// The 32x32 lists (`sizeId` 3) of the chroma components are not coded and
    /// zero. In 4:4:4 they are the same as for 16x16 (equation 7-50).
    pub coefficients: [[[u8; 64]; 6]; 4],
    /// `scaling_list_dc_coef_minus8` plus 8 for the 16x16 lists, then for the
    /// 32x32 lists.
    pub dc_coefficients: [[u8; 6]; 2],
}

/// The default for 4x4 blocks (table 7-5).
const FLAT: [u8; 64] = {
    let mut list = [0; 64];
    let mut index = 0;
    while index < 16 {
        list[index] = 16;
        index += 1;
    }
    list
};

/// The default for intra prediction of larger blocks (table 7-6).
#[rustfmt::skip]
const INTRA: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18,
    17, 18, 18, 17, 18, 21, 19, 20, 21, 20, 19, 21, 24, 22, 22, 24,
    24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];

/// The default for inter prediction of larger blocks (table 7-6).
#[rustfmt::skip]
const INTER: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18,
    18, 18, 18, 18, 18, 20, 20, 20, 20, 20, 20, 20, 24, 24, 24, 24,
    24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28,
    28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];

impl ScalingListData {
    pub(super) fn read(reader: &mut BitReader) -> Result<Box<Self>> {
        let mut data = Box::new(Self {
            coefficients: [[[0; 64]; 6]; 4],
            dc_coefficients: [[0; 6]; 2],
        });
        for size_id in 0..4 {
            // Only luma has lists for the largest size.
            let step = if size_id == 3 { 3 } else { 1 };
            for matrix_id in (0..6).step_by(step) {
                let (list, dc) = data.read_list(reader, size_id, matrix_id, step)?;
                data.coefficients[size_id][matrix_id] = list;
                if size_id > 1 {
                    data.dc_coefficients[size_id - 2][matrix_id] = dc;
                }
            }
        }
        Ok(data)
    }

    /// Reads a list and its first coefficient, which is only used for sizes
    /// above 8x8.
    fn read_list(
        &self,
        reader: &mut BitReader,
        size_id: usize,
        matrix_id: usize,
        step: usize,
    ) -> Result<([u8; 64], u8)> {
        // scaling_list_pred_mode_flag
        if !reader.flag()? {
            let delta = reader.ue_max(5, "scaling_list_pred_matrix_id_delta")? as usize;
            if delta == 0 {
                let default = match (size_id, matrix_id) {
                    (0, _) => FLAT,
                    (_, 0..3) => INTRA,
                    _ => INTER,
                };
                return Ok((default, 16));
            }
            let reference = matrix_id
                .checked_sub(delta * step)
                .ok_or(Error::Invalid("scaling_list_pred_matrix_id_delta"))?;
            let dc = match size_id {
                2 | 3 => self.dc_coefficients[size_id - 2][reference],
                _ => 0,
            };
            return Ok((self.coefficients[size_id][reference], dc));
        }

        let mut next = 8;
        if size_id > 1 {
            let dc = reader.se()?;
            if !(-7..=247).contains(&dc) {
                return Err(Error::Invalid("scaling_list_dc_coef_minus8"));
            }
            next = dc + 8;
        }
        let dc = next as u8;
        let mut list = [0; 64];
        for coefficient in &mut list[..64.min(1 << (4 + 2 * size_id))] {
            // scaling_list_delta_coef
            next = next.wrapping_add(reader.se()?) & 0xff;
            *coefficient = next as u8;
        }
        Ok((list, dc))
    }
}
