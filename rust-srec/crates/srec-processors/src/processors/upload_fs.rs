//! Shared path-normalization, command-line chunking, local-file
//! fingerprinting, and verified source-cleanup helpers for netdisk upload
//! processors (`BaiduPcsProcessor`, `AliyunPanProcessor`).

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tracing::warn;

use super::traits::{
    LocalFileFingerprint, ProcessorContext, ProcessorInput, TimeAnchor, UploadItemStatus,
    UploadResultItem,
};
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{SkipReason, SkippedInput};

/// Bytes of local paths handed to one CLI `upload` invocation. Windows limits
/// a command line to 32,767 characters and the fixed arguments, the remote
/// directory, and path quoting take the rest; a batch that does not fit runs
/// as several invocations within the same attempt.
pub(super) const UPLOAD_ARGS_BUDGET: usize = 24 * 1024;

/// Files up to this size are fully SHA-256 hashed for version verification;
/// larger recordings hash head, middle, and tail 64 KiB slices alongside
/// OS file identity and change-time metadata to avoid re-reading gigabytes.
const FULL_FINGERPRINT_HASH_MAX_BYTES: u64 = 4 * 1024 * 1024;
const SAMPLE_FINGERPRINT_SLICE_BYTES: usize = 64 * 1024;

/// Split `paths` into runs whose summed length (plus quoting and a separator
/// per path) stays within `budget`. A single path longer than the budget
/// forms its own run so nothing is dropped.
pub(super) fn chunk_by_argument_budget(paths: &[String], budget: usize) -> Vec<Vec<String>> {
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut used = 0usize;
    for path in paths {
        let cost = path.len().saturating_add(3);
        if !current.is_empty() && used.saturating_add(cost) > budget {
            chunks.push(std::mem::take(&mut current));
            used = 0;
        }
        current.push(path.clone());
        used = used.saturating_add(cost);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Normalize a netdisk path with Go `path.Clean` semantics: forward-slash
/// separated, leading `/`, repeated slashes and `.` collapsed, `..` resolved,
/// and no trailing `/` (except root `/`). Does not trim whitespace inside
/// path segments so applying it repeatedly is strictly idempotent.
pub(super) fn normalize_remote_path(raw: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in raw.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segments.join("/"))
    }
}

/// Netdisk paths are always absolute and forward-slash separated, regardless
/// of the local OS separator. Trims outer whitespace once before cleaning.
pub(super) fn normalize_remote_dir(raw: &str) -> String {
    normalize_remote_path(raw.trim())
}

/// Resolve the remote destination directory with placeholder expansion,
/// normalized to an absolute forward-slash netdisk path.
pub(super) fn determine_remote_destination(
    input: &ProcessorInput,
    destination_root: Option<&str>,
    time_anchor: TimeAnchor,
) -> String {
    let raw = if let Some(out) = input.outputs.first() {
        out.clone()
    } else if let Some(root) = destination_root {
        root.to_string()
    } else {
        String::new()
    };

    let reference_timestamp_ms = time_anchor.reference_time(input).as_millisecond();
    let expanded = input.expand_placeholders(&raw, Some(reference_timestamp_ms));
    normalize_remote_dir(&expanded)
}

/// Inputs the upload CLI left alone because the remote already had them, in
/// input order, with the CLI's own words as the detail.
pub(super) fn build_skipped_inputs<S: AsRef<str>>(
    input: &ProcessorInput,
    skipped: &HashMap<String, S>,
    passed_on: impl Fn(&str) -> bool,
) -> Vec<SkippedInput> {
    input
        .inputs
        .iter()
        .filter_map(|path| {
            let reason = skipped.get(path)?.as_ref();
            Some(
                SkippedInput::new(
                    path.as_str(),
                    SkipReason::UnchangedOnRemote,
                    passed_on(path),
                )
                .with_detail(reason),
            )
        })
        .collect()
}

/// Per-file upload results in input order: completed and skipped files as the
/// CLI reported them, every other input failed with its last error.
pub(super) fn build_upload_results<C: AsRef<str>, S: AsRef<str>>(
    input: &ProcessorInput,
    completed: &HashMap<String, C>,
    skipped: &HashMap<String, S>,
    last_errors: &HashMap<String, String>,
    file_sizes: &HashMap<String, u64>,
    remote_dir: &str,
) -> Vec<UploadResultItem> {
    input
        .inputs
        .iter()
        .map(|path| {
            if let Some(remote) = completed.get(path) {
                UploadResultItem {
                    local_path: path.clone(),
                    remote_path: Some(remote.as_ref().to_owned()),
                    size_bytes: file_sizes.get(path).copied(),
                    status: UploadItemStatus::Completed,
                    error: None,
                }
            } else if let Some(reason) = skipped.get(path) {
                UploadResultItem {
                    local_path: path.clone(),
                    remote_path: Some(computed_remote_path(remote_dir, path)),
                    size_bytes: file_sizes.get(path).copied(),
                    status: UploadItemStatus::Skipped,
                    error: Some(reason.as_ref().to_owned()),
                }
            } else {
                UploadResultItem {
                    local_path: path.clone(),
                    remote_path: None,
                    size_bytes: file_sizes.get(path).copied(),
                    status: UploadItemStatus::Failed,
                    error: last_errors.get(path).cloned(),
                }
            }
        })
        .collect()
}

/// Remote path of one input directly under `remote_dir`, splitting on both
/// separators so Windows paths recorded in job rows resolve identically on
/// any host OS.
pub(super) fn computed_remote_path(remote_dir: &str, local_path: &str) -> String {
    let file_name = local_path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(local_path);
    let dir = normalize_remote_path(remote_dir);
    format!("{}/{}", dir.trim_end_matches('/'), file_name)
}

/// The path of `input` below `base_dir`, with forward slashes on every system,
/// as it is written to a tool's file list and appended to a remote folder.
pub(super) fn path_below(base_dir: &Path, input: &str) -> Option<String> {
    let below = Path::new(input).strip_prefix(base_dir).ok()?;
    let parts: Vec<_> = below
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    Some(parts.join("/"))
}

/// Refuse a batch with a path that `misread` says the tool cannot take from its
/// file list. The tool passes over a name it does not find and still succeeds,
/// so a later step would delete a file that was never uploaded.
pub(super) fn ensure_listable(
    tool: &str,
    base_dir: &Path,
    inputs: &[String],
    misread: impl Fn(&str) -> bool,
) -> Result<()> {
    let unlisted = inputs.iter().find(|input| {
        path_below(base_dir, input).is_none_or(|path| path.contains(['\n', '\r']) || misread(&path))
    });
    match unlisted {
        Some(input) => Err(srec_core::CoreError::Validation(format!(
            "{tool} cannot upload {input} together with other files because of its name; rename it"
        ))),
        None => Ok(()),
    }
}

/// Refuse a batch when two inputs share the same file name and would therefore
/// collide directly under `remote_dir`.
pub(super) fn ensure_unique_remote_filenames(paths: &[String], remote_dir: &str) -> Result<()> {
    let mut remote_names: HashMap<String, &String> = HashMap::new();
    for path in paths {
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(path)
            .to_string();
        if let Some(earlier) = remote_names.insert(name.clone(), path) {
            return Err(srec_core::CoreError::Validation(format!(
                "Inputs {earlier} and {path} would both upload as {}/{name}; rename one or upload them in separate steps",
                remote_dir.trim_end_matches('/')
            )));
        }
    }
    Ok(())
}

/// Snapshot `(size, mtime, file_id, change_time, content_sha256)` from a
/// single open file handle so carry-forward, in-run retries, and source
/// cleanup detect both same-size/preserved-mtime replacements and in-place
/// content edits.
pub(super) async fn local_file_fingerprint(path: &Path) -> Option<LocalFileFingerprint> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(&path).ok()?;
        fingerprint_from_file(&mut file)
    })
    .await
    .ok()
    .flatten()
}

/// Revalidate `path` against `expected` immediately before deleting it so a
/// source replaced after earlier checks is never deleted. A source that
/// [`ProcessorContext::keeps_source`] holds back stays too.
pub(super) async fn verify_and_remove_source(
    path: &str,
    expected: LocalFileFingerprint,
    ctx: &ProcessorContext,
) -> bool {
    if ctx.keeps_source(path).await {
        return false;
    }
    let path_buf = PathBuf::from(path);
    let outcome =
        tokio::task::spawn_blocking(move || verify_and_remove_sync(&path_buf, expected)).await;
    match outcome {
        Ok(VerifiedRemoval::Removed | VerifiedRemoval::AlreadyAbsent) => true,
        Ok(VerifiedRemoval::Changed) => {
            ctx.warn(format!(
                "Skipping source removal for {path}: local file changed since it was uploaded"
            ));
            false
        }
        Ok(VerifiedRemoval::Failed(error)) => {
            warn!(path = %path, %error, "Failed to remove uploaded source");
            ctx.warn(format!("Failed to remove uploaded source {path}: {error}"));
            false
        }
        Err(error) => {
            warn!(path = %path, %error, "Source removal task failed");
            ctx.warn(format!("Failed to remove uploaded source {path}: {error}"));
            false
        }
    }
}

enum VerifiedRemoval {
    Removed,
    AlreadyAbsent,
    Changed,
    Failed(std::io::Error),
}

fn system_time_to_unix_parts(time: std::time::SystemTime) -> Option<(i64, u32)> {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => Some((
            i64::try_from(duration.as_secs()).ok()?,
            duration.subsec_nanos(),
        )),
        Err(before_epoch) => {
            let duration = before_epoch.duration();
            let secs = i64::try_from(duration.as_secs()).ok()?;
            let nanos = duration.subsec_nanos();
            if nanos == 0 {
                Some((-secs, 0))
            } else {
                Some((-secs - 1, 1_000_000_000 - nanos))
            }
        }
    }
}

struct PlatformFileIdentity {
    file_id: Option<(u64, u64)>,
    change_time: Option<(i64, u32)>,
}

#[cfg(unix)]
fn platform_file_identity(file: &std::fs::File, meta: &std::fs::Metadata) -> PlatformFileIdentity {
    use std::os::unix::fs::MetadataExt;
    let _ = file;
    let file_id = Some((meta.dev(), meta.ino()));
    let change_time = u32::try_from(meta.ctime_nsec())
        .ok()
        .map(|ns| (meta.ctime(), ns));
    PlatformFileIdentity {
        file_id,
        change_time,
    }
}

#[cfg(windows)]
fn platform_file_identity(file: &std::fs::File, _meta: &std::fs::Metadata) -> PlatformFileIdentity {
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };

    let handle = file.as_raw_handle();
    // SAFETY: `handle` is an open file handle owned by `file` for the duration
    // of this call, and `info` is a properly aligned output buffer.
    let file_id = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = zeroed();
        if GetFileInformationByHandle(handle, &mut info) != 0 {
            let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            Some((u64::from(info.dwVolumeSerialNumber), index))
        } else {
            None
        }
    };
    // SAFETY: `handle` is an open file handle owned by `file` for the duration
    // of this call, and `basic` is a properly aligned `FILE_BASIC_INFO` buffer
    // matching `FileBasicInfo` and the passed byte size.
    let change_time = unsafe {
        let mut basic: FILE_BASIC_INFO = zeroed();
        if GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ) != 0
            && basic.ChangeTime > 0
        {
            let secs = basic.ChangeTime.div_euclid(10_000_000);
            let subsec_nanos = (basic.ChangeTime.rem_euclid(10_000_000) as u32) * 100;
            Some((secs, subsec_nanos))
        } else {
            None
        }
    };
    PlatformFileIdentity {
        file_id,
        change_time,
    }
}

#[cfg(not(any(unix, windows)))]
fn platform_file_identity(
    _file: &std::fs::File,
    _meta: &std::fs::Metadata,
) -> PlatformFileIdentity {
    PlatformFileIdentity {
        file_id: None,
        change_time: None,
    }
}

fn hash_file_slice(
    file: &mut std::fs::File,
    hasher: &mut Sha256,
    offset: u64,
    mut remaining: usize,
    buf: &mut [u8],
) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    while remaining > 0 {
        let to_read = remaining.min(buf.len());
        let n = file.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "file shrank while computing fingerprint",
            ));
        }
        hasher.update(&buf[..n]);
        remaining -= n;
    }
    Ok(())
}

fn fingerprint_from_file(file: &mut std::fs::File) -> Option<LocalFileFingerprint> {
    let meta = file.metadata().ok()?;
    let size_bytes = meta.len();
    let (modified_secs, modified_subsec_nanos) = system_time_to_unix_parts(meta.modified().ok()?)?;
    let PlatformFileIdentity {
        file_id,
        change_time,
    } = platform_file_identity(file, &meta);

    let mut hasher = Sha256::new();
    hasher.update(size_bytes.to_le_bytes());
    let mut buf = [0u8; 64 * 1024];
    // Hash the entire file when small or when the OS/filesystem does not
    // provide a kernel-maintained change time (`ctime` / NTFS `ChangeTime`).
    if size_bytes <= FULL_FINGERPRINT_HASH_MAX_BYTES || change_time.is_none() {
        file.seek(SeekFrom::Start(0)).ok()?;
        let mut total = 0u64;
        loop {
            let n = file.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hasher.update(&buf[..n]);
        }
        if total != size_bytes {
            return None;
        }
    } else {
        let slice_len = SAMPLE_FINGERPRINT_SLICE_BYTES;
        let mid_offset = (size_bytes / 2).saturating_sub((slice_len / 2) as u64);
        let tail_offset = size_bytes.saturating_sub(slice_len as u64);
        hash_file_slice(file, &mut hasher, 0, slice_len, &mut buf).ok()?;
        hash_file_slice(file, &mut hasher, mid_offset, slice_len, &mut buf).ok()?;
        hash_file_slice(file, &mut hasher, tail_offset, slice_len, &mut buf).ok()?;
    }

    // Re-check metadata on the same handle after reading to fail closed if
    // the file was written while we were hashing it.
    let after = file.metadata().ok()?;
    let (after_mod_secs, after_mod_nanos) = system_time_to_unix_parts(after.modified().ok()?)?;
    let after_identity = platform_file_identity(file, &after);
    if after.len() != size_bytes
        || after_mod_secs != modified_secs
        || after_mod_nanos != modified_subsec_nanos
        || after_identity.file_id != file_id
        || after_identity.change_time != change_time
    {
        return None;
    }

    let content_sha256: [u8; 32] = hasher.finalize().into();
    Some(LocalFileFingerprint {
        size_bytes,
        modified_secs,
        modified_subsec_nanos,
        file_id,
        change_time,
        content_sha256,
    })
}

#[cfg(windows)]
fn verify_and_remove_sync(path: &Path, expected: LocalFileFingerprint) -> VerifiedRemoval {
    use std::mem::{size_of, zeroed};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
    };

    // Open the final component without following reparse points (so a symlink's
    // target can never be opened or deleted) and without FILE_SHARE_WRITE (so
    // no concurrent writer can modify the file between verification and
    // handle-bound deletion).
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return VerifiedRemoval::AlreadyAbsent;
        }
        Err(error) => return VerifiedRemoval::Failed(error),
    };
    // SAFETY: `file` owns the open handle for the duration of this call and
    // `info` is a properly aligned output buffer.
    let is_reparse_point = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = zeroed();
        GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0
            || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    };
    if is_reparse_point || fingerprint_from_file(&mut file) != Some(expected) {
        return VerifiedRemoval::Changed;
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: `file` is a valid open handle with DELETE access and `disposition`
    // is a properly aligned `FILE_DISPOSITION_INFO` valid for the call.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok != 0 {
        // Dropping `file` closes the last handle and completes deletion.
        drop(file);
        VerifiedRemoval::Removed
    } else {
        VerifiedRemoval::Failed(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn verify_and_remove_sync(path: &Path, expected: LocalFileFingerprint) -> VerifiedRemoval {
    // Do not follow or delete symlink inputs during source cleanup.
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => return VerifiedRemoval::Changed,
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return VerifiedRemoval::AlreadyAbsent;
        }
        Err(error) => return VerifiedRemoval::Failed(error),
    }
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return VerifiedRemoval::AlreadyAbsent;
        }
        Err(error) => return VerifiedRemoval::Failed(error),
    };
    if fingerprint_from_file(&mut file) != Some(expected) {
        return VerifiedRemoval::Changed;
    }
    #[cfg(unix)]
    if let Some((expected_dev, expected_ino)) = expected.file_id {
        use std::os::unix::fs::MetadataExt;
        match std::fs::symlink_metadata(path) {
            Ok(meta)
                if !meta.file_type().is_symlink()
                    && meta.dev() == expected_dev
                    && meta.ino() == expected_ino => {}
            Ok(_) => return VerifiedRemoval::Changed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return VerifiedRemoval::AlreadyAbsent;
            }
            Err(error) => return VerifiedRemoval::Failed(error),
        }
    }
    drop(file);
    match std::fs::remove_file(path) {
        Ok(()) => VerifiedRemoval::Removed,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            VerifiedRemoval::AlreadyAbsent
        }
        Err(error) => VerifiedRemoval::Failed(error),
    }
}
