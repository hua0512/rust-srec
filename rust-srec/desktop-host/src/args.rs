use std::path::PathBuf;

use clap::Parser;

/// Backend process of the Rust-Srec desktop app. The app starts it; running it
/// by hand is only useful for debugging.
#[derive(Debug, Parser)]
#[command(version)]
pub(crate) struct Args {
    /// Folder of the database, the settings files and the default recordings folder
    #[arg(long)]
    pub(crate) data_dir: PathBuf,

    /// Folder of the log files
    #[arg(long)]
    pub(crate) log_dir: PathBuf,

    /// Port to serve the API on; any free port when it is 0 or taken
    #[arg(long, default_value_t = 0)]
    pub(crate) port: u16,

    /// The user's videos folder, where a new installation keeps its recordings.
    /// Without it they go into the data folder
    #[arg(long)]
    pub(crate) videos_dir: Option<PathBuf>,

    /// Program that sign-in to the computer should start. Without it, starting
    /// with the computer is not offered
    #[arg(long)]
    pub(crate) app_path: Option<PathBuf>,
}

pub(crate) fn parse() -> Args {
    Args::parse()
}
