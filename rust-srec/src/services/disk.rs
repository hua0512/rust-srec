//! Which disk a path is on, and how full it is.

use std::path::{Path, PathBuf};

use sysinfo::Disks;

/// A mounted disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub mount_point: PathBuf,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// The disk with the longest mount point containing `path`, or `None` when no
/// listed one contains it. Asks the operating system about every disk, so it
/// can block.
pub fn disk_containing(path: &Path) -> Result<Option<Disk>, sysinfo::Error> {
    Ok(Disks::new_with_refreshed_list()?
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| Disk {
            mount_point: disk.mount_point().to_path_buf(),
            total_bytes: disk.total_space(),
            available_bytes: disk.available_space(),
        }))
}
