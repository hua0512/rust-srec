//! Where recordings and the app's own files are, and how full their disk is.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rust_srec::backend::{self, Disk, disk_containing};
use serde::{Deserialize, Serialize};

use crate::desktop_media::{output_folder_root, require_local};
use crate::desktop_settings::{BackendMode, resolve_configured_output_folder};
use crate::host::HostState;

/// The folder inside the Docker image, which a new database names.
const DOCKER_OUTPUT_FOLDER: &str = "/app/output";

/// The folder made inside the user's videos folder.
const VIDEOS_SUBFOLDER: &str = "Rust-Srec";

/// How long counting the files of both folders may take. A library of many
/// thousand files on a network drive goes without its size.
const FOLDER_SIZE_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn database_path(data_dir: &Path) -> PathBuf {
    data_dir.join("srec.db")
}

/// Whether an output folder is still the one a new database starts with.
pub(crate) fn is_docker_default(output_folder: &str) -> bool {
    let output_folder = output_folder.trim();
    output_folder.is_empty() || output_folder == DOCKER_OUTPUT_FOLDER
}

/// Where recordings go until the user chooses a folder.
pub(crate) fn default_recordings_folder(state: &HostState) -> PathBuf {
    match &state.videos_dir {
        // Recordings of an installation that is already set up are looked for
        // in the data folder.
        Some(videos_dir) if !state.desktop_settings().setup_done => {
            videos_dir.join(VIDEOS_SUBFOLDER)
        }
        _ => state.data_dir.join("output"),
    }
}

/// The folder all recordings are under. After a failed start it comes straight
/// from the database file.
pub(crate) async fn recordings_folder(state: &HostState) -> PathBuf {
    let configured = match state.backend() {
        Some(_) => resolve_configured_output_folder(state).await,
        None => backend::stored_output_folder(&database_path(&state.data_dir))
            .await
            .inspect_err(|error| {
                tracing::debug!(%error, "Could not read the recordings folder from the database");
            })
            .unwrap_or_default(),
    };
    configured
        .filter(|folder| !is_docker_default(folder))
        .map(|folder| output_folder_root(&folder).to_string())
        .filter(|root| !root.is_empty())
        .map_or_else(|| default_recordings_folder(state), PathBuf::from)
}

pub(crate) async fn create_recordings_folder(state: &HostState) -> Result<(), String> {
    let folder = recordings_folder(state).await;
    run_blocking(move || create_writable(&folder)).await?
}

/// Record into `path` from now on. Files that are already recorded, and
/// recordings that are running, stay where they are. The part of the setting
/// that names a folder per streamer or day is kept.
pub(crate) async fn set_recordings_folder(state: &HostState, path: &str) -> Result<String, String> {
    require_local(state)?;
    let container = state
        .backend()
        .ok_or_else(|| "The recorder is not running".to_string())?;

    let folder = PathBuf::from(path.trim());
    if !folder.is_absolute() {
        return Err("The recordings folder must be an absolute path".to_string());
    }
    // Both start a placeholder in the output folder setting.
    if path.contains(['{', '%']) {
        return Err("The recordings folder cannot have { or % in its name".to_string());
    }
    run_blocking({
        let folder = folder.clone();
        move || create_writable(&folder)
    })
    .await??;

    let config_service = container.config_service();
    let mut config = config_service
        .get_global_config()
        .await
        .map_err(|error| format!("Failed to load the recorder settings: {error}"))?;
    config.output_folder = with_folder(&config.output_folder, &folder);
    config_service
        .update_global_config(&config)
        .await
        .map_err(|error| format!("Failed to store the recordings folder: {error}"))?;
    Ok(config.output_folder)
}

/// `output_folder` with the folder it starts with replaced.
fn with_folder(output_folder: &str, folder: &Path) -> String {
    let template = &output_folder[output_folder_root(output_folder).len()..];
    if template.is_empty() {
        return folder.to_string_lossy().into_owned();
    }
    folder.join(template).to_string_lossy().into_owned()
}

fn create_writable(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
    let probe = folder.join(format!(".rust-srec-{}", std::process::id()));
    File::create_new(&probe)
        .and_then(|file| {
            drop(file);
            fs::remove_file(&probe)
        })
        .map_err(|error| format!("Could not write to {}: {error}", folder.display()))
}

/// The folder whose disk is asked about.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiskOf {
    Recordings,
    AppData,
}

/// How full a disk is, and what the app has on it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiskUsage {
    total_bytes: u64,
    free_bytes: u64,
    /// `None` when the recordings are on another disk, or on a server.
    recordings: Option<FolderUsage>,
    /// The database and the logs. `None` when they are on another disk.
    app_data: Option<FolderUsage>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct FolderUsage {
    path: PathBuf,
    /// `None` when counting took too long.
    bytes: Option<u64>,
}

/// Measure the disk `of` is on. `None` when the system does not list it, as
/// with some network folders.
pub(crate) async fn disk_usage(state: &HostState, of: DiskOf) -> Result<Option<DiskUsage>, String> {
    let recordings = match state.active_backend_mode {
        BackendMode::Local => Some(recordings_folder(state).await),
        BackendMode::Remote => None,
    };
    let data_dir = state.data_dir.clone();
    let log_dir = state.log_dir.clone();
    run_blocking(move || {
        measure(of, recordings, &data_dir, &log_dir, FOLDER_SIZE_TIMEOUT)
            .map_err(|error| format!("Failed to read the disk usage: {error}"))
    })
    .await?
}

fn measure(
    of: DiskOf,
    recordings: Option<PathBuf>,
    data_dir: &Path,
    log_dir: &Path,
    timeout: Duration,
) -> io::Result<Option<DiskUsage>> {
    let deadline = Instant::now() + timeout;
    let recordings = recordings
        .map(|folder| -> io::Result<_> {
            let disk = disk_of(&folder)?;
            Ok((folder, disk))
        })
        .transpose()?;
    let data_disk = disk_of(data_dir)?;

    let disk = match of {
        DiskOf::Recordings => recordings.as_ref().and_then(|(_, disk)| disk.clone()),
        DiskOf::AppData => data_disk.clone(),
    };
    let Some(disk) = disk else {
        return Ok(None);
    };
    let on_disk = |other: &Option<Disk>| {
        other.as_ref().map(|disk| &disk.mount_point) == Some(&disk.mount_point)
    };

    // One folder may be inside the other, and each file belongs to one of them.
    let app_data = on_disk(&data_disk).then(|| {
        let skipped = recordings.as_ref().map(|(folder, _)| folder.as_path());
        let mut folders = vec![data_dir];
        if !log_dir.starts_with(data_dir) {
            folders.push(log_dir);
        }
        FolderUsage {
            path: data_dir.to_path_buf(),
            bytes: folders
                .into_iter()
                .map(|folder| folder_size(folder, skipped, deadline))
                .sum(),
        }
    });
    let recordings = recordings
        .filter(|(_, disk)| on_disk(disk))
        .map(|(path, _)| FolderUsage {
            bytes: folder_size(&path, Some(data_dir), deadline),
            path,
        });
    Ok(Some(DiskUsage {
        total_bytes: disk.total_bytes,
        free_bytes: disk.available_bytes,
        recordings,
        app_data,
    }))
}

/// The disk of `folder`, or of the closest folder above it that exists.
fn disk_of(folder: &Path) -> io::Result<Option<Disk>> {
    let Some(existing) = folder
        .ancestors()
        .find_map(|folder| dunce::canonicalize(folder).ok())
    else {
        return Ok(None);
    };
    disk_containing(&existing).map_err(io::Error::other)
}

/// The size of all files under `root` outside `skipped`, or `None` when they
/// are not counted by `deadline`. A folder that cannot be read counts as empty.
fn folder_size(root: &Path, skipped: Option<&Path>, deadline: Instant) -> Option<u64> {
    let mut bytes = 0_u64;
    let mut folders = VecDeque::from([root.to_path_buf()]);
    while let Some(folder) = folders.pop_front() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if Instant::now() >= deadline {
                return None;
            }
            // Of a link this is the link itself, so nothing outside is counted.
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_file() {
                bytes = bytes.saturating_add(metadata.len());
            } else if metadata.is_dir() {
                let path = entry.path();
                if Some(path.as_os_str()) != skipped.map(Path::as_os_str) {
                    folders.push_back(path);
                }
            }
        }
    }
    Some(bytes)
}

async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("A file task failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(30);

    #[test]
    fn a_new_folder_keeps_the_placeholders() {
        let folder = Path::new("/media/rec");
        assert_eq!(with_folder("/data/output", folder), "/media/rec");
        assert_eq!(
            Path::new(&with_folder("/data/{streamer}/%Y-%m", folder)),
            folder.join("{streamer}/%Y-%m")
        );
    }

    #[test]
    fn each_file_counts_for_one_folder() {
        let temp = tempfile::tempdir().expect("create temp dir");
        let data_dir = temp.path().join("data");
        let recordings = data_dir.join("output");
        let log_dir = temp.path().join("logs");
        for (folder, name, bytes) in [
            (&data_dir, "srec.db", 100),
            (&log_dir, "rust-srec.log", 20),
            (&recordings.join("streamer"), "stream.flv", 3000),
        ] {
            fs::create_dir_all(folder).expect("create folder");
            fs::write(folder.join(name), vec![0; bytes]).expect("write file");
        }

        let deadline = Instant::now() + TIMEOUT;
        assert_eq!(
            folder_size(&data_dir, Some(&recordings), deadline),
            Some(100)
        );

        let Some(usage) = measure(
            DiskOf::AppData,
            Some(recordings.clone()),
            &data_dir,
            &log_dir,
            TIMEOUT,
        )
        .expect("measure the disk") else {
            // A container without a listed disk under its temp folder.
            return;
        };

        assert!(usage.free_bytes <= usage.total_bytes);
        assert_eq!(
            usage.recordings,
            Some(FolderUsage {
                path: recordings,
                bytes: Some(3000)
            })
        );
        assert_eq!(
            usage.app_data,
            Some(FolderUsage {
                path: data_dir,
                bytes: Some(120)
            })
        );
    }

    #[test]
    fn counting_stops_at_the_deadline() {
        let temp = tempfile::tempdir().expect("create temp dir");
        fs::write(temp.path().join("file"), "data").expect("write file");
        assert_eq!(folder_size(temp.path(), None, Instant::now()), None);
    }
}
