//! Files the app window saves: exports, logs, the recovery key and, from a
//! remote server, recordings.
//!
//! The page follows a download link and the webview does the transfer. The
//! webview shows no download UI of its own once a handler is set, so the page
//! learns how each save went from [`FILE_SAVE_EVENT`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use tauri::webview::DownloadEvent;
use tauri::{Emitter, Manager, Url, Webview};

/// Reports a save to the window that started it.
const FILE_SAVE_EVENT: &str = "rust-srec://file-save";

#[derive(Debug, Clone, serde::Serialize)]
struct FileSavePayload<'a> {
    /// The link the page followed, by which it recognizes its save.
    url: &'a str,
    #[serde(flatten)]
    status: FileSaveStatus,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum FileSaveStatus {
    Started,
    Saved {
        path: String,
        /// Bytes on disk. WebKitGTK reports a transfer that was cut short as
        /// complete, so the page compares this with what it expects.
        size: u64,
    },
    Failed,
}

/// The files the webview is writing now, each with the link it came from.
#[derive(Default)]
struct ActiveSaves(Mutex<Vec<(Url, PathBuf)>>);

impl ActiveSaves {
    /// Picks the file in `folder` that the download of `url` is written to.
    ///
    /// `suggested` contributes only its file name. The result neither exists
    /// nor belongs to another running save, whose file may not be there yet.
    fn begin(&self, url: &Url, folder: &Path, suggested: &Path) -> io::Result<PathBuf> {
        let name = suggested
            .file_name()
            .map_or(Path::new("download"), Path::new);
        std::fs::create_dir_all(folder)?;

        let mut active = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let is_free = |path: &PathBuf| {
            path.symlink_metadata().is_err() && !active.iter().any(|(_, taken)| taken == path)
        };
        let stem = name.file_stem().unwrap_or_default().to_string_lossy();
        let extension = name.extension().map_or_else(String::new, |extension| {
            format!(".{}", extension.to_string_lossy())
        });
        let path = std::iter::once(folder.join(name))
            .chain((1_u32..).map(|n| folder.join(format!("{stem} ({n}){extension}"))))
            .find(is_free)
            .ok_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists))?;
        active.push((url.clone(), path.clone()));
        Ok(path)
    }

    /// The file the download of `url` was written to and its size, if it was
    /// written.
    ///
    /// macOS reports no path, so the one chosen in [`Self::begin`] is used.
    /// The file has to be there: the page tells users to rely on it.
    fn finish(
        &self,
        url: &Url,
        reported: Option<PathBuf>,
        success: bool,
    ) -> Option<(PathBuf, u64)> {
        let chosen = {
            let mut active = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            active
                .iter()
                .position(|(active_url, _)| active_url == url)
                .map(|index| active.remove(index).1)
        };
        let path = chosen.or(reported).filter(|_| success)?;
        let metadata = path.metadata().ok().filter(std::fs::Metadata::is_file)?;
        Some((path, metadata.len()))
    }
}

/// The download handler for a window whose page saves files.
///
/// Files go to the user's Downloads folder, or the home folder on a system
/// that defines none.
pub(crate) fn handler() -> impl Fn(Webview, DownloadEvent<'_>) -> bool + Send + Sync + 'static {
    let active = ActiveSaves::default();
    move |webview, event| match event {
        DownloadEvent::Requested { url, destination } => {
            let paths = webview.app_handle().path();
            let chosen = paths
                .download_dir()
                .or_else(|_| paths.home_dir())
                .map_err(io::Error::other)
                .and_then(|folder| active.begin(&url, &folder, destination));
            match chosen {
                Ok(path) => {
                    *destination = path;
                    report(&webview, &url, FileSaveStatus::Started);
                    true
                }
                Err(error) => {
                    log::error!("Cannot save a file to the Downloads folder: {error}");
                    report(&webview, &url, FileSaveStatus::Failed);
                    false
                }
            }
        }
        DownloadEvent::Finished { url, path, success } => {
            let status = match active.finish(&url, path, success) {
                Some((path, size)) => FileSaveStatus::Saved {
                    path: path.to_string_lossy().into_owned(),
                    size,
                },
                None => {
                    log::warn!("The webview could not save a file");
                    FileSaveStatus::Failed
                }
            };
            report(&webview, &url, status);
            true
        }
        _ => true,
    }
}

/// The link can carry an access token, so it goes only to its own page and
/// never to the log.
fn report(webview: &Webview, url: &Url, status: FileSaveStatus) {
    let payload = FileSavePayload {
        url: url.as_str(),
        status,
    };
    if let Err(error) = webview.emit_to(webview.label(), FILE_SAVE_EVENT, payload) {
        log::warn!("Failed to report a file save to the page: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn url(path: &str) -> Url {
        Url::parse(&format!("http://127.0.0.1:1/{path}")).expect("url")
    }

    #[test]
    fn a_save_never_takes_an_existing_or_reserved_file() {
        let dir = TempDir::new("file-saves");
        let folder = dir.path().join("Downloads");
        let saves = ActiveSaves::default();
        let begin = |link: &str| {
            saves
                .begin(&url(link), &folder, Path::new("/elsewhere/backup.json"))
                .expect("destination")
        };

        let first = begin("first");
        assert_eq!(first, folder.join("backup.json"));
        // Nothing is written yet, and the name is still taken.
        assert_eq!(begin("second"), folder.join("backup (1).json"));

        std::fs::write(&first, b"{}").expect("write download");
        assert_eq!(saves.finish(&url("first"), None, true), Some((first, 2)));
        assert_eq!(begin("third"), folder.join("backup (2).json"));
    }

    #[test]
    fn only_a_finished_save_with_its_file_in_place_counts_as_saved() {
        let dir = TempDir::new("file-saves-outcome");
        let saves = ActiveSaves::default();
        let link = url("key");
        let name = Path::new("key.txt");

        let path = saves.begin(&link, dir.path(), name).expect("destination");
        assert_eq!(saves.finish(&link, None, true), None);

        assert_eq!(
            saves.begin(&link, dir.path(), name).expect("destination"),
            path
        );
        std::fs::write(&path, b"partial").expect("write download");
        assert_eq!(saves.finish(&link, None, false), None);
    }
}
