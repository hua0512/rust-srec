//! Process-isolated runtime supervision.

mod deadline;
mod generation;
mod supervisor;

pub use generation::RuntimeLease;
pub(crate) use generation::state_dir_from_database_url;
pub(crate) use supervisor::{
    RuntimeTermination, WorkerShutdownReason, database_url_from_env, is_worker_process,
    supervise_current_executable, wait_for_worker_start, worker_shutdown_schedule,
};
