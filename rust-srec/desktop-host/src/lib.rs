//! The desktop app's backend process.
//!
//! The Electron shell starts this program and exchanges one JSON message per
//! line with it over stdin and stdout (`protocol.rs`). It runs the recorder and
//! its REST API, and owns the rules the shell only displays: settings, sign-in,
//! boot failures, tray texts and update checks.

use std::process::ExitCode;

mod activity;
mod args;
mod autostart;
mod boot;
mod boot_error;
mod commands;
mod deep_link;
mod desktop_media;
mod desktop_notifications;
mod desktop_settings;
mod host;
mod i18n;
mod json_file;
mod protocol;
mod signals;
mod sleep_inhibitor;
mod stdio;
mod storage;
#[cfg(test)]
mod test_support;
mod tool_check;
mod tray;
#[cfg(target_os = "linux")]
mod tray_area;
mod updates;

rust_i18n::i18n!("locales", fallback = "en");

/// Run the host until the shell asks it to stop, closes its end of stdin, or a
/// critical part of the backend fails.
pub fn run() -> ExitCode {
    let args = args::parse();
    // Before anything can log or start a process: both would otherwise use the
    // streams the protocol runs on.
    let stdio = match stdio::claim() {
        Ok(stdio) => stdio,
        Err(error) => {
            eprintln!("Failed to take over the standard streams: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Failed to start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(host::serve(args, stdio));
    // Everything that must finish was drained by `serve`. A blocking task still
    // running now, such as a DNS lookup, must not keep the process alive.
    runtime.shutdown_background();
    code
}
