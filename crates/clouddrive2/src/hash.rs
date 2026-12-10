//! The file hashes CloudDrive2 asks for during a remote upload.
//!
//! MD5 and SHA-1 are reported as lower-case hex. `PikPakSha1` is the SHA-1
//! of the concatenated SHA-1 digests of consecutive segments of the file,
//! reported as upper-case hex; the segment size depends on the file size
//! ([`pikpak_segment_size`]).

use std::fs::File;
use std::io::{self, Read};
use std::num::NonZeroU64;
use std::path::Path;

use md5::Md5;
use sha1::digest::Output;
use sha1::{Digest, Sha1};

use crate::{Error, HashRequest, HashType};

const READ_BUFFER_LEN: usize = 1024 * 1024;
const MIB: u64 = 1024 * 1024;

/// A hash to compute over a whole file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashAlgorithm {
    /// MD5 of the file and, with a block size, of each consecutive block of
    /// that many bytes (the last block may be shorter).
    Md5 {
        block_size: Option<NonZeroU64>,
    },
    Sha1,
    /// SHA-1 over the SHA-1 digests of consecutive segments of
    /// `segment_size` bytes.
    PikPakSha1 {
        segment_size: NonZeroU64,
    },
}

impl HashAlgorithm {
    /// The algorithm `request` asks for on a file of `file_size` bytes, or
    /// `None` for a hash type this crate cannot compute.
    pub fn for_request(request: &HashRequest, file_size: u64) -> Option<Self> {
        match request.hash_type {
            HashType::Md5 => Some(Self::Md5 {
                block_size: request
                    .block_size
                    .and_then(|size| NonZeroU64::new(size.into())),
            }),
            HashType::Sha1 => Some(Self::Sha1),
            HashType::PikPakSha1 => Some(Self::PikPakSha1 {
                segment_size: pikpak_segment_size(file_size),
            }),
            HashType::Other(_) => None,
        }
    }
}

/// The result of hashing a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HashOutput {
    /// The file hash, as CloudDrive2 expects it.
    pub value: String,
    /// Lower-case hex MD5 of each block, in order. Empty unless MD5 with a
    /// block size was asked for, and always empty for an empty file.
    pub block_hashes: Vec<String>,
    /// The bytes read, which is the file size unless the file changed.
    pub bytes_hashed: u64,
}

/// The `PikPakSha1` segment size for a file of `file_size` bytes: 256 KiB
/// up to 128 MiB, 512 KiB up to 256 MiB, 1 MiB up to 512 MiB, else 2 MiB.
pub fn pikpak_segment_size(file_size: u64) -> NonZeroU64 {
    let size = match file_size {
        size if size <= 128 * MIB => 256 * 1024,
        size if size <= 256 * MIB => 512 * 1024,
        size if size <= 512 * MIB => MIB,
        _ => 2 * MIB,
    };
    NonZeroU64::new(size).unwrap_or(NonZeroU64::MIN)
}

/// Hashes the file at `path`.
///
/// This blocks the calling thread for as long as reading the whole file
/// takes; call it from `tokio::task::spawn_blocking` in async code.
/// `progress` receives the bytes hashed so far after every read.
/// `is_cancelled` is checked before every read, and a `true` ends hashing
/// with [`Error::Cancelled`].
pub fn hash_file(
    path: &Path,
    algorithm: HashAlgorithm,
    progress: impl FnMut(u64),
    is_cancelled: impl Fn() -> bool,
) -> Result<HashOutput, Error> {
    let io_error = |source| Error::Io {
        path: path.to_owned(),
        source,
    };
    let file = File::open(path).map_err(io_error)?;
    hash_reader(file, algorithm, progress, is_cancelled)
        .map_err(io_error)?
        .ok_or(Error::Cancelled)
}

/// [`hash_file`] over any reader. `Ok(None)` means cancelled.
pub(crate) fn hash_reader(
    mut reader: impl Read,
    algorithm: HashAlgorithm,
    mut progress: impl FnMut(u64),
    is_cancelled: impl Fn() -> bool,
) -> io::Result<Option<HashOutput>> {
    let mut state = HashState::new(algorithm);
    let mut buffer = vec![0; READ_BUFFER_LEN];
    let mut bytes_hashed = 0u64;
    loop {
        if is_cancelled() {
            return Ok(None);
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        state.update(&buffer[..read]);
        bytes_hashed += read as u64;
        progress(bytes_hashed);
    }
    Ok(Some(state.finish(bytes_hashed)))
}

enum HashState {
    Md5 {
        file: Md5,
        blocks: Option<Blocks<Md5>>,
    },
    Sha1(Sha1),
    PikPakSha1 {
        segments: Blocks<Sha1>,
        outer: Sha1,
    },
}

impl HashState {
    fn new(algorithm: HashAlgorithm) -> Self {
        match algorithm {
            HashAlgorithm::Md5 { block_size } => Self::Md5 {
                file: Md5::new(),
                blocks: block_size.map(Blocks::new),
            },
            HashAlgorithm::Sha1 => Self::Sha1(Sha1::new()),
            HashAlgorithm::PikPakSha1 { segment_size } => Self::PikPakSha1 {
                segments: Blocks::new(segment_size),
                outer: Sha1::new(),
            },
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Md5 { file, blocks } => {
                file.update(data);
                if let Some(blocks) = blocks {
                    blocks.update(data);
                }
            }
            Self::Sha1(hasher) => hasher.update(data),
            Self::PikPakSha1 { segments, outer } => {
                segments.update(data);
                for digest in segments.done.drain(..) {
                    outer.update(digest);
                }
            }
        }
    }

    fn finish(self, bytes_hashed: u64) -> HashOutput {
        let (value, block_hashes) = match self {
            Self::Md5 { file, blocks } => {
                let block_hashes = blocks
                    .map(|blocks| blocks.finish().iter().map(hex::encode).collect())
                    .unwrap_or_default();
                (hex::encode(file.finalize()), block_hashes)
            }
            Self::Sha1(hasher) => (hex::encode(hasher.finalize()), Vec::new()),
            Self::PikPakSha1 {
                segments,
                mut outer,
            } => {
                for digest in segments.finish() {
                    outer.update(digest);
                }
                (hex::encode_upper(outer.finalize()), Vec::new())
            }
        };
        HashOutput {
            value,
            block_hashes,
            bytes_hashed,
        }
    }
}

/// Digests of consecutive fixed-size blocks, filled to their exact size
/// however the input is split into reads.
struct Blocks<D: Digest> {
    size: u64,
    filled: u64,
    current: D,
    done: Vec<Output<D>>,
}

impl<D: Digest> Blocks<D> {
    fn new(size: NonZeroU64) -> Self {
        Self {
            size: size.get(),
            filled: 0,
            current: D::new(),
            done: Vec::new(),
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let room = self.size - self.filled;
            let take = usize::try_from(room).map_or(data.len(), |room| room.min(data.len()));
            self.current.update(&data[..take]);
            self.filled += take as u64;
            data = &data[take..];
            if self.filled == self.size {
                self.done
                    .push(std::mem::replace(&mut self.current, D::new()).finalize());
                self.filled = 0;
            }
        }
    }

    /// Every block digest, including a final partial block.
    fn finish(mut self) -> Vec<Output<D>> {
        if self.filled > 0 {
            self.done.push(self.current.finalize());
        }
        self.done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns at most `step` bytes per read, cycling through the step sizes.
    struct Trickle<'a> {
        data: &'a [u8],
        steps: &'a [usize],
        next: usize,
    }

    impl Read for Trickle<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let step = self.steps[self.next % self.steps.len()];
            self.next += 1;
            let len = step.min(self.data.len()).min(buffer.len());
            buffer[..len].copy_from_slice(&self.data[..len]);
            self.data = &self.data[len..];
            Ok(len)
        }
    }

    fn hash(data: &[u8], algorithm: HashAlgorithm) -> Vec<HashOutput> {
        // One read for everything, and reads that straddle block boundaries.
        [&[usize::MAX][..], &[3, 1, 5]]
            .into_iter()
            .map(|steps| {
                let reader = Trickle {
                    data,
                    steps,
                    next: 0,
                };
                hash_reader(reader, algorithm, |_| {}, || false)
                    .expect("read")
                    .expect("not cancelled")
            })
            .collect()
    }

    #[test]
    fn md5_blocks_cover_a_short_last_block() {
        let block_size = NonZeroU64::new(4);
        for output in hash(b"0123456789", HashAlgorithm::Md5 { block_size }) {
            assert_eq!(output.value, "781e5e245d69b566979b86e28d23f2c7");
            assert_eq!(
                output.block_hashes,
                [
                    "eb62f6b9306db575c2d596b1279627a4",
                    "6562c5c1f33db6e05a082a88cddab5ea",
                    "7647966b7343c29048673252e490f736",
                ]
            );
            assert_eq!(output.bytes_hashed, 10);
        }
    }

    #[test]
    fn pikpak_sha1_hashes_segment_digests_across_a_boundary() {
        let segment_size = NonZeroU64::new(4).expect("non-zero");
        for output in hash(b"0123456789", HashAlgorithm::PikPakSha1 { segment_size }) {
            assert_eq!(output.value, "6C0BD9CEC8DE265CB8CE722BCB30C80F9656E829");
            assert!(output.block_hashes.is_empty());
        }
    }

    #[test]
    fn pikpak_segment_size_steps_up_after_each_bound() {
        let kib = |size: u64| size * 1024;
        for (file_size, segment) in [
            (0, kib(256)),
            (128 * MIB, kib(256)),
            (128 * MIB + 1, kib(512)),
            (256 * MIB, kib(512)),
            (256 * MIB + 1, MIB),
            (512 * MIB, MIB),
            (512 * MIB + 1, 2 * MIB),
        ] {
            assert_eq!(pikpak_segment_size(file_size).get(), segment, "{file_size}");
        }
    }
}
