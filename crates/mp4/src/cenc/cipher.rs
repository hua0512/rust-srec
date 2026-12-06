//! AES-128 block cipher routines for ISO/IEC 23001-7 §10.1–§10.4 (`cenc`, `cbc1`, `cens`, `cbcs`).

use aes::{Aes128Dec, Aes128Enc};
use cipher::{Block, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};

use super::{ContentKey, ProtectionScheme};

const BLOCK_SIZE: usize = 16;

/// Number of 16-byte AES blocks processed per batch call.
///
/// 64 blocks (1 KiB) fits in L1 cache and is an exact multiple of the parallel
/// width of every `aes` backend (`U64` VAES-512, `U32`/`U16` VAES-256, `U8`
/// AES-NI and ARMv8 Crypto, and `U4` software fixslice).
const BATCH_BLOCKS: usize = 64;

/// Subsample clear/protected byte count pair (ISO/IEC 23001-7 §7.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Subsample {
    pub clear: usize,
    pub protected: usize,
}

/// Normalize an 8-byte or 16-byte CENC IV into a 16-byte initial block.
///
/// Per ISO/IEC 23001-7 §9.2, an 8-byte IV occupies the upper 64 bits with the
/// lower 64-bit block counter initialized to zero.
pub(crate) fn normalize_iv(iv: &[u8]) -> Option<[u8; BLOCK_SIZE]> {
    match iv.len() {
        8 => {
            let mut out = [0u8; BLOCK_SIZE];
            out[..8].copy_from_slice(iv);
            Some(out)
        }
        16 => {
            let mut out = [0u8; BLOCK_SIZE];
            out.copy_from_slice(iv);
            Some(out)
        }
        _ => None,
    }
}

/// Pre-expanded AES-128 key schedule matched to a protection scheme so callers
/// pay key expansion once per KID instead of once per sample.
///
/// CTR schemes (`cenc`, `cens`) only need encryption round keys; CBC decryption
/// (`cbc1`, `cbcs`) only needs decryption round keys.
pub(crate) enum SampleCipher {
    Ctr(Aes128Enc),
    Cbc(Aes128Dec),
}

impl SampleCipher {
    pub(crate) fn new(scheme: ProtectionScheme, key: &ContentKey) -> Self {
        match scheme {
            ProtectionScheme::Cenc | ProtectionScheme::Cens => {
                Self::Ctr(Aes128Enc::new(key.into()))
            }
            ProtectionScheme::Cbc1 | ProtectionScheme::Cbcs => {
                Self::Cbc(Aes128Dec::new(key.into()))
            }
        }
    }
}

/// Reusable stack scratch buffers for batched block encryption/decryption
/// across samples in a `traf`.
pub(crate) struct CipherScratch {
    blocks: [Block<Aes128Enc>; BATCH_BLOCKS],
    indices: [usize; BATCH_BLOCKS],
}

impl Default for CipherScratch {
    fn default() -> Self {
        Self {
            blocks: [Block::<Aes128Enc>::default(); BATCH_BLOCKS],
            indices: [0usize; BATCH_BLOCKS],
        }
    }
}

#[inline(always)]
fn xor_block(dst: &mut [u8; BLOCK_SIZE], mask: &[u8; BLOCK_SIZE]) {
    let a = u128::from_ne_bytes(*dst);
    let b = u128::from_ne_bytes(*mask);
    *dst = (a ^ b).to_ne_bytes();
}

#[inline(always)]
fn counter_block(counter_hi: [u8; 8], counter_lo: u64) -> Block<Aes128Enc> {
    let lo = counter_lo.to_be_bytes();
    let mut raw = [0u8; BLOCK_SIZE];
    raw[..8].copy_from_slice(&counter_hi);
    raw[8..16].copy_from_slice(&lo);
    raw.into()
}

/// AES-128-CTR state with a 64-bit big-endian block counter in bytes `8..16`
/// (ISO/IEC 23001-7 §9.2: wraps modulo 2^64 without carrying into `0..8`).
struct CencCtrState<'a> {
    cipher: &'a Aes128Enc,
    counter_hi: [u8; 8],
    counter_lo: u64,
    keystream: [u8; BLOCK_SIZE],
    /// Next unused byte index in `keystream`; `BLOCK_SIZE` means exhausted.
    offset: usize,
}

impl<'a> CencCtrState<'a> {
    fn new(cipher: &'a Aes128Enc, iv: [u8; BLOCK_SIZE]) -> Self {
        let mut counter_hi = [0u8; 8];
        counter_hi.copy_from_slice(&iv[..8]);
        let mut lo_bytes = [0u8; 8];
        lo_bytes.copy_from_slice(&iv[8..16]);
        Self {
            cipher,
            counter_hi,
            counter_lo: u64::from_be_bytes(lo_bytes),
            keystream: [0u8; BLOCK_SIZE],
            offset: BLOCK_SIZE,
        }
    }

    /// XOR `data` with the continuous CTR keystream (used by `cenc` §10.1 and
    /// full-encryption `cens` with `crypt == 0 && skip == 0`).
    fn apply_continuous(&mut self, mut data: &mut [u8], scratch: &mut CipherScratch) {
        if self.offset < BLOCK_SIZE && !data.is_empty() {
            let avail = BLOCK_SIZE - self.offset;
            let take = avail.min(data.len());
            for (b, &k) in data[..take]
                .iter_mut()
                .zip(&self.keystream[self.offset..self.offset + take])
            {
                *b ^= k;
            }
            self.offset += take;
            data = &mut data[take..];
        }

        let (full_blocks, tail) = data.as_chunks_mut::<BLOCK_SIZE>();
        for chunk in full_blocks.chunks_mut(BATCH_BLOCKS) {
            let n = chunk.len();
            let ks = &mut scratch.blocks[..n];
            let base = self.counter_lo;
            for (i, slot) in ks.iter_mut().enumerate() {
                *slot = counter_block(self.counter_hi, base.wrapping_add(i as u64));
            }
            self.counter_lo = base.wrapping_add(n as u64);
            self.cipher.encrypt_blocks(ks);
            for (dst, mask) in chunk.iter_mut().zip(ks.iter()) {
                xor_block(dst, mask.as_ref());
            }
        }

        if !tail.is_empty() {
            let tail_len = tail.len();
            let mut block = counter_block(self.counter_hi, self.counter_lo);
            self.counter_lo = self.counter_lo.wrapping_add(1);
            self.cipher.encrypt_block(&mut block);
            self.keystream = block.into();
            for (b, &k) in tail.iter_mut().zip(&self.keystream[..tail_len]) {
                *b ^= k;
            }
            self.offset = tail_len;
        }
    }

    /// XOR patterned 16-byte blocks in `range` with consecutive CTR blocks
    /// (used by patterned `cens` §10.3, where skipped blocks do not advance the counter).
    fn apply_patterned(
        &mut self,
        range: &mut [u8],
        crypt_byte_block: u8,
        skip_byte_block: u8,
        scratch: &mut CipherScratch,
    ) {
        let blocks = range.as_chunks_mut::<BLOCK_SIZE>().0;
        let crypt = usize::from(crypt_byte_block);
        let skip = usize::from(skip_byte_block);
        if crypt == 0 || blocks.is_empty() {
            return;
        }

        let mut count = 0usize;
        let mut idx = 0usize;
        while idx < blocks.len() {
            let enc_end = (idx + crypt).min(blocks.len());
            for bi in idx..enc_end {
                scratch.indices[count] = bi;
                count += 1;
                if count == BATCH_BLOCKS {
                    self.flush_patterned_batch(blocks, count, scratch);
                    count = 0;
                }
            }
            idx = enc_end + skip;
        }
        if count > 0 {
            self.flush_patterned_batch(blocks, count, scratch);
        }
    }

    fn flush_patterned_batch(
        &mut self,
        blocks: &mut [[u8; BLOCK_SIZE]],
        count: usize,
        scratch: &mut CipherScratch,
    ) {
        let ks = &mut scratch.blocks[..count];
        let base = self.counter_lo;
        for (i, slot) in ks.iter_mut().enumerate() {
            *slot = counter_block(self.counter_hi, base.wrapping_add(i as u64));
        }
        self.counter_lo = base.wrapping_add(count as u64);
        self.cipher.encrypt_blocks(ks);
        for (&bi, mask) in scratch.indices[..count].iter().zip(ks.iter()) {
            xor_block(&mut blocks[bi], mask.as_ref());
        }
    }
}

/// AES-128-CBC (no padding) decryption state.
struct CencCbcDecryptState<'a> {
    cipher: &'a Aes128Dec,
    iv: [u8; BLOCK_SIZE],
}

impl<'a> CencCbcDecryptState<'a> {
    fn new(cipher: &'a Aes128Dec, iv: [u8; BLOCK_SIZE]) -> Self {
        Self { cipher, iv }
    }

    fn reset_iv(&mut self, iv: [u8; BLOCK_SIZE]) {
        self.iv = iv;
    }

    /// Decrypt every full 16-byte block in `range` using batched parallel AES
    /// decryption (CBC decryption has no inter-block AES dependency).
    fn decrypt_contiguous(&mut self, range: &mut [u8], scratch: &mut CipherScratch) {
        let blocks = range.as_chunks_mut::<BLOCK_SIZE>().0;
        for chunk in blocks.chunks_mut(BATCH_BLOCKS) {
            let n = chunk.len();
            let pt = &mut scratch.blocks[..n];
            for (dst, src) in pt.iter_mut().zip(chunk.iter()) {
                *dst = (*src).into();
            }
            self.cipher.decrypt_blocks(pt);

            let mut prev = self.iv;
            for (dst, dec) in chunk.iter_mut().zip(pt.iter()) {
                let saved_ct = *dst;
                let mut out: [u8; BLOCK_SIZE] = (*dec).into();
                xor_block(&mut out, &prev);
                *dst = out;
                prev = saved_ct;
            }
            self.iv = prev;
        }
    }

    /// Decrypt patterned 16-byte blocks in `range`, chaining CBC across skipped
    /// blocks (ISO/IEC 23001-7 §10.4).
    fn decrypt_patterned(
        &mut self,
        range: &mut [u8],
        crypt_byte_block: u8,
        skip_byte_block: u8,
        scratch: &mut CipherScratch,
    ) {
        if crypt_byte_block == 0 && skip_byte_block == 0 {
            self.decrypt_contiguous(range, scratch);
            return;
        }
        let blocks = range.as_chunks_mut::<BLOCK_SIZE>().0;
        let crypt = usize::from(crypt_byte_block);
        let skip = usize::from(skip_byte_block);
        if crypt == 0 || blocks.is_empty() {
            return;
        }

        let mut count = 0usize;
        let mut idx = 0usize;
        while idx < blocks.len() {
            let enc_end = (idx + crypt).min(blocks.len());
            for bi in idx..enc_end {
                scratch.indices[count] = bi;
                scratch.blocks[count] = blocks[bi].into();
                count += 1;
                if count == BATCH_BLOCKS {
                    self.flush_patterned_batch(blocks, count, scratch);
                    count = 0;
                }
            }
            idx = enc_end + skip;
        }
        if count > 0 {
            self.flush_patterned_batch(blocks, count, scratch);
        }
    }

    fn flush_patterned_batch(
        &mut self,
        blocks: &mut [[u8; BLOCK_SIZE]],
        count: usize,
        scratch: &mut CipherScratch,
    ) {
        let pt = &mut scratch.blocks[..count];
        self.cipher.decrypt_blocks(pt);

        let mut prev = self.iv;
        for (&bi, dec) in scratch.indices[..count].iter().zip(pt.iter()) {
            let saved_ct = blocks[bi];
            let mut out: [u8; BLOCK_SIZE] = (*dec).into();
            xor_block(&mut out, &prev);
            blocks[bi] = out;
            prev = saved_ct;
        }
        self.iv = prev;
    }
}

/// Visit each protected byte range of `sample` (either the whole sample when
/// `subsamples` is `None`, or each subsample's protected slice in order).
fn for_each_protected_range(
    sample: &mut [u8],
    subsamples: Option<&[Subsample]>,
    mut f: impl FnMut(&mut [u8]),
) {
    match subsamples {
        None => f(sample),
        Some(entries) => {
            let mut pos = 0;
            for sub in entries {
                pos += sub.clear;
                let end = pos + sub.protected;
                f(&mut sample[pos..end]);
                pos = end;
            }
        }
    }
}

/// Decrypt a single sample payload in place using a pre-expanded [`SampleCipher`]
/// and reusable [`CipherScratch`].
///
/// When `subsamples` is `None`, full-sample decryption applies. When `Some`,
/// the caller has already verified that the subsample byte lengths sum to
/// `sample.len()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn decrypt_sample_with_cipher(
    scheme: ProtectionScheme,
    cipher: &SampleCipher,
    iv: [u8; BLOCK_SIZE],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
    scratch: &mut CipherScratch,
) {
    match (scheme, cipher) {
        (ProtectionScheme::Cenc, SampleCipher::Ctr(enc)) => {
            decrypt_cenc(enc, iv, subsamples, sample, scratch);
        }
        (ProtectionScheme::Cbc1, SampleCipher::Cbc(dec)) => {
            decrypt_cbc1(dec, iv, subsamples, sample, scratch);
        }
        (ProtectionScheme::Cens, SampleCipher::Ctr(enc)) => {
            decrypt_cens(
                enc,
                iv,
                crypt_byte_block,
                skip_byte_block,
                subsamples,
                sample,
                scratch,
            );
        }
        (ProtectionScheme::Cbcs, SampleCipher::Cbc(dec)) => {
            decrypt_cbcs(
                dec,
                iv,
                crypt_byte_block,
                skip_byte_block,
                subsamples,
                sample,
                scratch,
            );
        }
        // `SampleCipher::new(scheme, key)` always pairs CTR/CBC with the scheme.
        _ => unreachable!("SampleCipher variant must match ProtectionScheme"),
    }
}

/// Convenience helper for decrypting a single sample in tests.
#[cfg(test)]
pub(crate) fn decrypt_sample_in_place(
    scheme: ProtectionScheme,
    key: &ContentKey,
    iv: [u8; BLOCK_SIZE],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
) {
    let cipher = SampleCipher::new(scheme, key);
    let mut scratch = CipherScratch::default();
    decrypt_sample_with_cipher(
        scheme,
        &cipher,
        iv,
        crypt_byte_block,
        skip_byte_block,
        subsamples,
        sample,
        &mut scratch,
    );
}

/// ISO/IEC 23001-7 §10.1 (`cenc`): continuous AES-128-CTR across all protected
/// ranges of the sample, including partial trailing bytes.
fn decrypt_cenc(
    cipher: &Aes128Enc,
    iv: [u8; BLOCK_SIZE],
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
    scratch: &mut CipherScratch,
) {
    let mut ctr = CencCtrState::new(cipher, iv);
    for_each_protected_range(sample, subsamples, |range| {
        ctr.apply_continuous(range, scratch);
    });
}

/// ISO/IEC 23001-7 §10.2 (`cbc1`): AES-128-CBC (no padding), chaining across
/// protected ranges of the sample; partial trailing bytes (< 16) remain clear.
fn decrypt_cbc1(
    cipher: &Aes128Dec,
    iv: [u8; BLOCK_SIZE],
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
    scratch: &mut CipherScratch,
) {
    let mut cbc = CencCbcDecryptState::new(cipher, iv);
    for_each_protected_range(sample, subsamples, |range| {
        cbc.decrypt_contiguous(range, scratch);
    });
}

/// ISO/IEC 23001-7 §10.3 (`cens`): AES-128-CTR with repeating block pattern.
///
/// - When `crypt_byte_block == 0 && skip_byte_block == 0`, behaves as full CTR
///   encryption (`cenc`).
/// - Otherwise, the pattern restarts at the start of each protected range;
///   only complete 16-byte blocks participate, trailing `< 16` bytes stay
///   clear, and the CTR counter increments only for encrypted blocks while
///   continuing across subsamples within the same sample.
fn decrypt_cens(
    cipher: &Aes128Enc,
    iv: [u8; BLOCK_SIZE],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
    scratch: &mut CipherScratch,
) {
    if crypt_byte_block == 0 && skip_byte_block == 0 {
        decrypt_cenc(cipher, iv, subsamples, sample, scratch);
        return;
    }
    if crypt_byte_block == 0 {
        return;
    }

    let mut ctr = CencCtrState::new(cipher, iv);
    for_each_protected_range(sample, subsamples, |range| {
        ctr.apply_patterned(range, crypt_byte_block, skip_byte_block, scratch);
    });
}

/// ISO/IEC 23001-7 §10.4 (`cbcs`): AES-128-CBC with repeating block pattern.
///
/// - At the start of every protected range (full sample or each subsample),
///   both the CBC IV and the block pattern reset to the sample/constant IV.
/// - Within a protected range, CBC chains across skipped blocks (the last
///   ciphertext block before a skip seeds the first block after the skip).
/// - When `crypt_byte_block == 0 && skip_byte_block == 0` (standard for audio
///   tracks), every complete 16-byte block is decrypted.
/// - Partial trailing bytes (< 16) always stay clear.
fn decrypt_cbcs(
    cipher: &Aes128Dec,
    iv: [u8; BLOCK_SIZE],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
    scratch: &mut CipherScratch,
) {
    if crypt_byte_block == 0 && skip_byte_block > 0 {
        return;
    }
    let mut cbc = CencCbcDecryptState::new(cipher, iv);
    for_each_protected_range(sample, subsamples, |range| {
        cbc.reset_iv(iv);
        cbc.decrypt_patterned(range, crypt_byte_block, skip_byte_block, scratch);
    });
}

/// Visit every encrypted 16-byte block in `range` under a repeating
/// `crypt:skip` stripe pattern (test-only helper for CBC encryption).
#[cfg(test)]
fn for_each_patterned_block(
    range: &mut [u8],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    mut f: impl FnMut(&mut [u8; BLOCK_SIZE]),
) {
    let blocks = range.as_chunks_mut::<BLOCK_SIZE>().0;
    if crypt_byte_block == 0 && skip_byte_block == 0 {
        for block in blocks {
            f(block);
        }
        return;
    }
    let crypt = usize::from(crypt_byte_block);
    let skip = usize::from(skip_byte_block);
    if crypt == 0 {
        return;
    }
    let mut idx = 0;
    while idx < blocks.len() {
        let enc_end = (idx + crypt).min(blocks.len());
        for block in &mut blocks[idx..enc_end] {
            f(block);
        }
        idx = enc_end + skip;
    }
}

/// Encrypt a single sample in place (test-only counterpart to [`decrypt_sample_in_place`]).
#[cfg(test)]
pub(crate) fn encrypt_sample_in_place(
    scheme: ProtectionScheme,
    key: &ContentKey,
    iv: [u8; BLOCK_SIZE],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
) {
    match scheme {
        // CTR encryption and decryption are identical XOR operations.
        ProtectionScheme::Cenc | ProtectionScheme::Cens => {
            decrypt_sample_in_place(
                scheme,
                key,
                iv,
                crypt_byte_block,
                skip_byte_block,
                subsamples,
                sample,
            );
        }
        ProtectionScheme::Cbc1 => encrypt_cbc1(key, iv, subsamples, sample),
        ProtectionScheme::Cbcs => {
            encrypt_cbcs(
                key,
                iv,
                crypt_byte_block,
                skip_byte_block,
                subsamples,
                sample,
            );
        }
    }
}

#[cfg(test)]
fn encrypt_cbc_block(cipher: &Aes128Enc, iv: &mut [u8; BLOCK_SIZE], chunk: &mut [u8; BLOCK_SIZE]) {
    let mut xored = *chunk;
    xor_block(&mut xored, iv);
    let mut block = xored.into();
    cipher.encrypt_block(&mut block);
    let ct: [u8; BLOCK_SIZE] = block.into();
    *chunk = ct;
    *iv = ct;
}

#[cfg(test)]
fn encrypt_cbc1(
    key: &ContentKey,
    mut iv: [u8; BLOCK_SIZE],
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
) {
    let cipher = Aes128Enc::new(key.into());
    for_each_protected_range(sample, subsamples, |range| {
        for chunk in range.as_chunks_mut::<BLOCK_SIZE>().0 {
            encrypt_cbc_block(&cipher, &mut iv, chunk);
        }
    });
}

#[cfg(test)]
fn encrypt_cbcs(
    key: &ContentKey,
    iv: [u8; BLOCK_SIZE],
    crypt_byte_block: u8,
    skip_byte_block: u8,
    subsamples: Option<&[Subsample]>,
    sample: &mut [u8],
) {
    if crypt_byte_block == 0 && skip_byte_block > 0 {
        return;
    }
    let cipher = Aes128Enc::new(key.into());
    for_each_protected_range(sample, subsamples, |range| {
        let mut chain_iv = iv;
        for_each_patterned_block(range, crypt_byte_block, skip_byte_block, |block| {
            encrypt_cbc_block(&cipher, &mut chain_iv, block);
        });
    });
}
