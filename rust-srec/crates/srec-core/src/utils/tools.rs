//! Paths of the external tools the app runs.

/// The path to run an external tool from: `configured` when set, otherwise the
/// `env_var` environment variable, otherwise `default`.
pub fn resolve(configured: Option<&str>, env_var: &str, default: &str) -> String {
    configured
        .map(str::to_owned)
        .or_else(|| std::env::var(env_var).ok())
        .unwrap_or_else(|| default.to_owned())
}

/// Whether `command` names a file a job could run: a path is checked as
/// given, and a bare name is looked up in each `PATH` directory. On Windows a
/// name without an extension also matches its `.exe`, the one extension
/// `std::process::Command` adds. This blocks on the filesystem.
pub fn is_runnable(command: &str) -> bool {
    let path = std::path::Path::new(command);
    if command.is_empty() {
        return false;
    }
    if path.is_absolute() || path.components().count() > 1 {
        return candidates(path)
            .iter()
            .any(|candidate| is_executable(candidate));
    }
    let Some(directories) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&directories).any(|directory| {
        candidates(&directory.join(path))
            .iter()
            .any(|candidate| is_executable(candidate))
    })
}

fn candidates(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut candidates = vec![path.to_path_buf()];
    if cfg!(windows) && path.extension().is_none() {
        candidates.push(path.with_extension("exe"));
    }
    candidates
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    path.is_file()
}
