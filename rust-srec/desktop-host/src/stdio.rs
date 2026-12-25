//! Taking the standard streams for the protocol.
//!
//! Log output and child processes use the process's stdin and stdout by
//! default, and a single stray line in the protocol stream would corrupt it.

use std::fs::File;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::sync::mpsc;
use std::thread;

/// Printed chunks of up to 8 KiB that wait for the shell to read them.
const WAITING_CHUNKS: usize = 64;

/// The original stdin and stdout, private to this process.
pub(crate) struct ProtocolStdio {
    pub(crate) input: File,
    pub(crate) output: File,
}

/// A pipe whose content goes to `stderr` as far as the shell reads it.
///
/// Logging writes to stdout on the thread that logs. The shell does not read
/// while it shows a blocking dialog, and nobody does after it crashed, which is
/// when the recordings have to be finished. Writing to stderr itself would then
/// block every thread that logs, or fail and make it panic. Writing to this
/// pipe does neither: what the shell does not read in time is only missing
/// there, since the log files have all of it.
fn print_to_stderr(stderr: File) -> io::Result<PipeWriter> {
    let (printed, writer) = io::pipe()?;
    let (queue, chunks) = mpsc::sync_channel(WAITING_CHUNKS);
    thread::Builder::new()
        .name("stderr-writer".to_string())
        .spawn(move || write_chunks(stderr, &chunks))?;
    thread::Builder::new()
        .name("stdout-reader".to_string())
        .spawn(move || read_chunks(printed, &queue))?;
    Ok(writer)
}

fn read_chunks(mut printed: PipeReader, queue: &mpsc::SyncSender<Vec<u8>>) {
    let mut buffer = vec![0; 8 * 1024];
    loop {
        match printed.read(&mut buffer) {
            Ok(0) => return,
            // An error means that the shell does not read, or is gone.
            Ok(length) => drop(queue.try_send(buffer[..length].to_vec())),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

fn write_chunks(mut stderr: File, chunks: &mpsc::Receiver<Vec<u8>>) {
    for chunk in chunks {
        if stderr.write_all(&chunk).is_err() {
            return;
        }
    }
}

/// Keep the original stdin and stdout for the protocol, then point the
/// process's stdin at the null device and its stdout at [`print_to_stderr`].
///
/// The returned handles are not inherited by child processes, so the shell sees
/// the end of the stream when this process ends, whatever it left running.
#[cfg(unix)]
pub(crate) fn claim() -> io::Result<ProtocolStdio> {
    use std::os::fd::{AsFd, AsRawFd};

    // Duplicates made by the standard library are close-on-exec.
    let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);

    let stderr = File::from(io::stderr().as_fd().try_clone_to_owned()?);

    let null = File::open("/dev/null")?;
    replace_fd(null.as_raw_fd(), libc::STDIN_FILENO)?;
    replace_fd(print_to_stderr(stderr)?.as_raw_fd(), libc::STDOUT_FILENO)?;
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
    let stderr = File::from(io::stderr().as_handle().try_clone_to_owned()?);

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
    let printed = print_to_stderr(stderr)?.into_raw_handle();
    for (stream, handle) in [(STD_INPUT_HANDLE, null), (STD_OUTPUT_HANDLE, printed)] {
        // SAFETY: both handles were released by their owners above and stay
        // open for the life of the process.
        if unsafe { SetStdHandle(stream, handle as HANDLE) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }

    Ok(ProtocolStdio { input, output })
}
