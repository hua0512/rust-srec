//! Taking the standard streams for the protocol.
//!
//! Log output and child processes use the process's stdin and stdout by
//! default, and a single stray line in the protocol stream would corrupt it.

use std::fs::File;
use std::io;

/// The original stdin and stdout, private to this process.
pub(crate) struct ProtocolStdio {
    pub(crate) input: File,
    pub(crate) output: File,
}

/// Keep the original stdin and stdout for the protocol, then point the
/// process's stdin at the null device and its stdout at stderr.
///
/// The returned handles are not inherited by child processes, so the shell sees
/// the end of the stream when this process ends, whatever it left running.
#[cfg(unix)]
pub(crate) fn claim() -> io::Result<ProtocolStdio> {
    use std::os::fd::{AsFd, AsRawFd};

    // Duplicates made by the standard library are close-on-exec.
    let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);

    let null = File::open("/dev/null")?;
    replace_fd(null.as_raw_fd(), libc::STDIN_FILENO)?;
    replace_fd(libc::STDERR_FILENO, libc::STDOUT_FILENO)?;
    #[cfg(target_os = "linux")]
    close_inherited_files_on_exec();

    Ok(ProtocolStdio { input, output })
}

#[cfg(unix)]
fn replace_fd(source: libc::c_int, target: libc::c_int) -> io::Result<()> {
    // SAFETY: both descriptors are open for the whole call and `target` is a
    // standard stream, which no Rust object owns.
    if unsafe { libc::dup2(source, target) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Keep files this process inherited from the shell away from the tools it
/// starts. A recording can outlive the shell's windows, and an inherited file
/// would keep the shell's package mounted for as long as FFmpeg runs.
#[cfg(target_os = "linux")]
fn close_inherited_files_on_exec() {
    // SAFETY: with `CLOSE_RANGE_CLOEXEC` the call closes nothing, it only sets
    // the close-on-exec flag. Kernels before 5.11 reject it, which leaves the
    // descriptors as they were.
    unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        );
    }
}

/// See the Unix version. The original handles stay open because the C runtime
/// also refers to them; they only stop being inheritable.
#[cfg(windows)]
pub(crate) fn claim() -> io::Result<ProtocolStdio> {
    use std::os::windows::io::{AsHandle, AsRawHandle, IntoRawHandle};
    use windows_sys::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};

    // Duplicates made by the standard library are not inheritable.
    let input = File::from(io::stdin().as_handle().try_clone_to_owned()?);
    let output = File::from(io::stdout().as_handle().try_clone_to_owned()?);

    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        // SAFETY: the call only changes a flag of a handle this process owns.
        // A stream without a handle makes it fail, which is harmless: there is
        // nothing to inherit.
        unsafe {
            SetHandleInformation(handle as HANDLE, HANDLE_FLAG_INHERIT, 0);
        }
    }

    let null = File::open("NUL")?.into_raw_handle();
    let stderr = io::stderr().as_raw_handle();
    for (stream, handle) in [(STD_INPUT_HANDLE, null), (STD_OUTPUT_HANDLE, stderr)] {
        // SAFETY: `null` was released by its owner above and stays open for the
        // life of the process, as the stderr handle does.
        if unsafe { SetStdHandle(stream, handle as HANDLE) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }

    Ok(ProtocolStdio { input, output })
}
