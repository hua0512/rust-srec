//! Output-root write gate.
//!
//! Pauses recordings at the filesystem boundary when an output root becomes
//! unwritable, instead of letting the failure cascade through the engine
//! retry path → circuit breaker → DB error outbox.
//!
//! ## Design summary
//!
//! - **Per-root state machine.** Each unique output root (e.g. `/rec`) is
//!   tracked by a `RootEntry` with two states: `Healthy` and `Degraded`.
//! - **Lock-free fast path.** [`OutputRootGate::check`] on a Healthy root is
//!   a `DashMap::get` plus a single `AtomicU8::load`. No mutex on the hot path.
//! - **Single-flight cooldown via CAS.** When a root is Degraded, exactly one
//!   caller per cooldown period is allowed through to attempt the real
//!   `ensure_output_dir`. Other concurrent callers fast-reject with the cached
//!   error. The atomic-u64 `compare_exchange` on `last_attempt_unix` is the
//!   single-flight lock — there is no separate "Probing" state.
//! - **No background probe task.** The real `ensure_output_dir` call by the
//!   download manager *is* the probe. Mirrors the half-open pattern in
//!   [`crate::downloader::resilience::CircuitBreaker`].
//! - **One notification per transition.** The CAS that flips state from
//!   `Healthy → Degraded` is the same atomic that decides who emits the
//!   notification. No double-fire even under massive concurrent failure.
//! - **No Arc cycles.** The gate holds an optional [`Weak<dyn RuntimeAlertSink>`]
//!   and upgrades per emit, so gate/service lifetimes stay independent.
//!
//! ## What the gate does NOT do
//!
//! - It does not auto-recover stale Docker bind mounts. Recovery from that
//!   failure mode requires `CAP_SYS_ADMIN` in the host mount namespace,
//!   which an unprivileged container does not have. The gate stays Degraded
//!   until the container is restarted; at that point the gate state is
//!   in-memory only and is rebuilt from scratch. Streamers stored as
//!   `OutOfSpace` test their own root again after the restart, because the
//!   recovery hook fires only for a root this process saw fail.
//! - It does not run a background probe. See above.
//! - It does not reset engine circuit breakers explicitly. Engine breakers
//!   recover via their own half-open mechanism on the first download attempt
//!   after the gate flips healthy.
//!
//! ## Recovery hook
//!
//! On `Degraded → Healthy` transition the gate invokes a caller-injected
//! [`RecoveryHook`] closure that knows how to clear streamer state. This keeps
//! the gate ignorant of `StreamerManager` and avoids the dependency cycle
//! that would otherwise arise (gate is in `downloader::`, manager is in
//! `streamer::`, container wires both).

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use parking_lot::Mutex;
use tracing::{debug, info, warn};

use crate::downloader::engine::IoErrorKindSer;
use srec_core::domain::notification::{RuntimeAlert, RuntimeAlertSink};

/// Default cooldown between probe attempts on a degraded root.
///
/// Picked to roughly match the streamer error-backoff floor (60s for
/// `error_count == 3`) so a streamer that gets gate-blocked and rescheduled
/// via `set_infra_blocked` doesn't waste cycles on a gate that is still
/// inside its cooldown window.
pub const DEFAULT_GATE_COOLDOWN_SECS: u64 = 30;

/// `last_error` field prefix written by `set_infra_blocked` for the
/// `OutputRootUnavailable` reason. The recovery hook uses this prefix to
/// identify streamers whose backoff was caused by the gate (vs. unrelated
/// CDN/network failures) so it only resets the streamers it should.
pub const LAST_ERROR_GATE_PREFIX: &str = "output-root blocked:";

const STATE_HEALTHY: u8 = 0;
const STATE_DEGRADED: u8 = 1;

/// Closure called by [`OutputRootGate::mark_healthy`] when a root transitions
/// from `Degraded` back to `Healthy`. The closure is responsible for clearing
/// any streamer-level backoff that was caused by the gate. The gate itself
/// does not depend on `StreamerManager`; the closure is wired up in
/// `services::container` where both sides are in scope.
pub type RecoveryHook = Arc<dyn Fn(&Path) + Send + Sync>;

/// Error returned by [`OutputRootGate::check`] when the gate has blocked a
/// download from starting.
#[derive(Debug, Clone, thiserror::Error)]
#[error("output root {} is unwritable ({}): {message}", .root.display(), .kind.as_str())]
pub struct GateBlocked {
    /// The resolved root that is in the Degraded state.
    pub root: PathBuf,
    /// Classified io::ErrorKind of the most recent failure on this root.
    pub kind: IoErrorKindSer,
    /// Human-readable message from the most recent failure (passed through
    /// from the original `io::Error::to_string()`).
    pub message: String,
}

/// Snapshot of one tracked root, used by the `/health` endpoint.
#[derive(Debug, Clone)]
pub struct RootHealth {
    pub root: PathBuf,
    pub state: RootHealthState,
    /// Wall-clock seconds since the most recent attempt against this root.
    /// `None` when the gate has been Healthy and never recorded a failure.
    pub seconds_since_last_attempt: Option<u64>,
    /// Number of downloads rejected since the most recent transition into
    /// Degraded. Resets to zero on `mark_healthy`.
    pub rejected_count: u64,
    /// `Some(kind, msg)` when Degraded; `None` when Healthy.
    pub last_error: Option<(IoErrorKindSer, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootHealthState {
    Healthy,
    Degraded,
}

#[derive(Debug)]
struct RootEntry {
    /// `STATE_HEALTHY` or `STATE_DEGRADED`. Read on the hot path.
    state: AtomicU8,
    /// Unix seconds of the most recent attempt against this root. Updated via
    /// `compare_exchange` to claim the single-flight probe slot.
    last_attempt_unix: AtomicU64,
    /// Cold metadata. Only touched on transitions, snapshots, and the slow
    /// reject path (where one extra mutex acquisition is fine).
    meta: Mutex<RootMeta>,
}

#[derive(Debug)]
struct RootMeta {
    since_unix: u64,
    last_error_kind: IoErrorKindSer,
    last_error_msg: String,
    rejected_count: u64,
}

impl RootEntry {
    fn new_degraded(kind: IoErrorKindSer, msg: String) -> Self {
        let now = unix_now();
        Self {
            state: AtomicU8::new(STATE_DEGRADED),
            last_attempt_unix: AtomicU64::new(now),
            meta: Mutex::new(RootMeta {
                since_unix: now,
                last_error_kind: kind,
                last_error_msg: msg,
                rejected_count: 0,
            }),
        }
    }
}

/// The output-root write gate.
///
/// See module-level docs for the design summary. Construct one per
/// [`crate::downloader::manager::DownloadManager`] and share via `Arc`.
pub struct OutputRootGate {
    roots: DashMap<PathBuf, Arc<RootEntry>>,
    alert_sink: Option<Weak<dyn RuntimeAlertSink>>,
    recovery_hook: RecoveryHook,
    configured_roots: Vec<PathBuf>,
    cooldown: Duration,
}

impl OutputRootGate {
    /// Construct a new gate.
    ///
    /// `configured_roots` is the optional list of explicit root paths from the
    /// `RUST_SREC_OUTPUT_ROOTS` env var. When unset, `resolve_root` falls
    /// back to a 2-component heuristic. Paths are normalized before being
    /// stored so `/rec`, `/rec/`, and `/rec/./` all hash to the same key.
    pub fn new(
        alert_sink: Option<Weak<dyn RuntimeAlertSink>>,
        recovery_hook: RecoveryHook,
        configured_roots: Vec<PathBuf>,
        cooldown: Duration,
    ) -> Arc<Self> {
        let normalized: Vec<PathBuf> = configured_roots
            .into_iter()
            .map(|p| normalize_root(&p))
            .collect();
        Arc::new(Self {
            roots: DashMap::new(),
            alert_sink,
            recovery_hook,
            configured_roots: normalized,
            cooldown,
        })
    }

    pub fn configured_paths(&self) -> &[PathBuf] {
        &self.configured_roots
    }

    /// Find a concrete probe directory whose gate key equals the fully expanded runtime
    /// directory's key. Unknown placeholders after that key are safe; earlier ones are not.
    /// Probe the deepest concrete directory, not a potentially read-only ancestor gate key.
    pub fn probe_path_for_template(&self, template: &str) -> Option<PathBuf> {
        // Literal percent escapes participate in real root identity. Genuine
        // time tokens remain unresolved and cannot extend the concrete prefix.
        let key = self.resolve_path(Path::new(&template.replace("%%", "%")));
        let prefix = concrete_template_prefix(template);
        if contains_placeholder(Path::new(template))
            && self.configured_roots.iter().any(|configured| {
                configured != &key && configured.starts_with(normalize_root(&prefix))
            })
        {
            // An unknown suffix might choose a longer explicit prefix after expansion.
            // Explicit boundaries are probed separately; do not invent this template's key.
            return None;
        }
        if !prefix
            .components()
            .any(|part| matches!(part, Component::Normal(_)))
            || self.resolve_path(&prefix) != key
        {
            return None;
        }
        Some(prefix)
    }

    /// Hot-path check called before every download `prepare_output_dir`.
    ///
    /// Returns `Ok(())` if the caller may proceed to the real `ensure_output_dir`
    /// (root is Healthy, or Degraded with cooldown elapsed and we won the
    /// single-flight CAS). Returns `Err(GateBlocked)` if the caller should
    /// fast-reject without touching the filesystem or the engine.
    pub fn check(&self, output_dir: &Path) -> Result<(), GateBlocked> {
        self.check_with_clock(output_dir, unix_now)
    }

    fn check_with_clock(
        &self,
        output_dir: &Path,
        now: impl FnOnce() -> u64,
    ) -> Result<(), GateBlocked> {
        // Fast path: if the gate has never recorded a failure, the map is
        // empty and we can return without resolving the root or hashing
        // anything. This is the steady state for healthy systems.
        if self.roots.is_empty() {
            return Ok(());
        }

        let root = resolve_root(output_dir, &self.configured_roots);
        let entry = match self.roots.get(&root) {
            Some(e) => e.clone(),
            None => return Ok(()),
        };

        if entry.state.load(Ordering::Acquire) == STATE_HEALTHY {
            return Ok(());
        }

        // Degraded path. Decide whether to allow this caller through (winning
        // the single-flight CAS) or fast-reject.
        let now = now();
        let last = entry.last_attempt_unix.load(Ordering::Acquire);
        let cooldown_secs = self.cooldown.as_secs().max(1);

        if now.saturating_sub(last) < cooldown_secs {
            // Still inside cooldown — fast-reject.
            return Err(self.build_blocked(&root, &entry));
        }

        // Cooldown elapsed. Try to claim the probe slot via CAS. Exactly one
        // caller wins regardless of how many arrive simultaneously.
        match entry.last_attempt_unix.compare_exchange(
            last,
            now,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                debug!(
                    root = %root.display(),
                    "OutputRootGate single-flight probe slot claimed; allowing real ensure_output_dir"
                );
                Ok(())
            }
            Err(_) => Err(self.build_blocked(&root, &entry)),
        }
    }

    fn build_blocked(&self, root: &Path, entry: &Arc<RootEntry>) -> GateBlocked {
        let mut meta = entry.meta.lock();
        meta.rejected_count = meta.rejected_count.saturating_add(1);
        GateBlocked {
            root: root.to_path_buf(),
            kind: meta.last_error_kind,
            message: meta.last_error_msg.clone(),
        }
    }

    /// Slow-path: record a filesystem failure against an output root.
    ///
    /// Called from:
    /// - the manager pre-start hook when `ensure_output_dir` returns `Err`,
    /// - the engine stderr readers when a runtime ENOSPC signature is matched,
    /// - the startup probe.
    ///
    /// Idempotent: subsequent failures on an already-Degraded root just
    /// refresh the cached error message and bump `last_attempt_unix` to keep
    /// the cooldown window sliding. Only the first caller to flip
    /// `Healthy → Degraded` emits a notification.
    pub fn record_failure(&self, output_dir: &Path, err: &std::io::Error) {
        let root = resolve_root(output_dir, &self.configured_roots);
        let kind = IoErrorKindSer::from_io_kind(err.kind());
        let msg = err.to_string();

        // Insert-or-update. The entry constructor sets state = Degraded and
        // initializes meta atomically so any concurrent `check()` that lands
        // between the insert and our notification emit either sees Healthy
        // (returns Ok) or sees Degraded with valid meta (returns Err) —
        // never partial state.
        let entry = self
            .roots
            .entry(root.clone())
            .or_insert_with(|| Arc::new(RootEntry::new_degraded(kind, msg.clone())))
            .clone();

        // Existing entry: CAS Healthy → Degraded so exactly one caller emits
        // the notification per transition. Losers update meta only.
        let was_healthy = entry
            .state
            .compare_exchange(
                STATE_HEALTHY,
                STATE_DEGRADED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();

        if was_healthy {
            warn!(
                root = %root.display(),
                kind = kind.as_str(),
                error = %msg,
                "Output root marked Degraded; pausing downloads writing under this root"
            );
        } else {
            debug!(
                root = %root.display(),
                kind = kind.as_str(),
                error = %msg,
                "Refreshed Degraded root metadata"
            );
        }

        // Update cold metadata under the mutex.
        {
            let mut meta = entry.meta.lock();
            meta.last_error_kind = kind;
            meta.last_error_msg = msg;
            if was_healthy {
                meta.since_unix = unix_now();
                meta.rejected_count = 0;
            }
        }

        entry.last_attempt_unix.store(unix_now(), Ordering::Release);

        if was_healthy {
            self.spawn_notification(&root, kind);
        }
    }

    fn spawn_notification(&self, root: &Path, kind: IoErrorKindSer) {
        let path_str = root.display().to_string();
        let kind_str = kind.as_str().to_string();
        let Some(sink) = self.alert_sink.as_ref().and_then(Weak::upgrade) else {
            debug!("Alert sink absent or dropped before gate notification could fire");
            return;
        };
        sink.emit(RuntimeAlert::OutputPathInaccessible {
            path: path_str,
            error_kind: kind_str,
            timestamp: jiff::Timestamp::now(),
        });
    }

    /// Slow-path: transition a Degraded root back to Healthy.
    ///
    /// Called from the manager pre-start hook when the real `ensure_output_dir`
    /// returns `Ok` after winning the single-flight CAS. Idempotent — if the
    /// root is already Healthy or untracked, this is a no-op.
    pub fn mark_healthy(&self, output_dir: &Path) {
        let root = resolve_root(output_dir, &self.configured_roots);
        let Some(entry_ref) = self.roots.get(&root) else {
            return;
        };
        let entry = entry_ref.clone();
        drop(entry_ref);

        let was_degraded = entry
            .state
            .compare_exchange(
                STATE_DEGRADED,
                STATE_HEALTHY,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();

        if !was_degraded {
            return;
        }

        // Clear the cached metadata so the next reject path produces a clean
        // GateBlocked even if a stale concurrent caller reaches build_blocked
        // between this transition and the entry being removed.
        {
            let mut meta = entry.meta.lock();
            meta.rejected_count = 0;
        }

        info!(
            root = %root.display(),
            "Output root recovered: gate transitioned Degraded -> Healthy"
        );

        // The hook only snapshots affected IDs and hands async work to the
        // application task supervisor, so invoking it inline is non-blocking.
        (self.recovery_hook)(&root);
    }

    /// Snapshot for the `/health` endpoint. Returns one entry per tracked
    /// Resolve an `output_dir` to the gate key the gate would use internally,
    /// honoring the gate's `configured_roots`. Exposed so the download
    /// manager's rejection-event constructor can report the exact same path
    /// that `record_failure`/`mark_healthy`/`snapshot` would use as the
    /// DashMap key — otherwise the rejection payload, the gate state, and
    /// the health-endpoint output could show three different path
    /// representations of the same physical root.
    pub fn resolve_path(&self, output_dir: &Path) -> PathBuf {
        resolve_root(output_dir, &self.configured_roots)
    }

    /// Ends the cooldown of every tracked root, as if a cooldown had passed
    /// since its last attempt. The cooldown counts wall-clock seconds, which
    /// paused Tokio time does not move.
    #[cfg(any(test, feature = "test-support"))]
    pub fn end_cooldown_for_test(&self) {
        let cooldown = self.cooldown.as_secs().max(1);
        for entry in self.roots.iter() {
            let last = entry.last_attempt_unix.load(Ordering::Acquire);
            entry
                .last_attempt_unix
                .store(last.saturating_sub(cooldown), Ordering::Release);
        }
    }

    /// Snapshot for the `/health` endpoint. Returns one entry per tracked
    /// root, including healthy entries (which exist if the gate previously
    /// flipped to Degraded and back).
    pub fn snapshot(&self) -> Vec<RootHealth> {
        let now = unix_now();
        self.roots
            .iter()
            .map(|kv| {
                let root = kv.key().clone();
                let entry = kv.value();
                let state = if entry.state.load(Ordering::Acquire) == STATE_DEGRADED {
                    RootHealthState::Degraded
                } else {
                    RootHealthState::Healthy
                };
                let last_attempt = entry.last_attempt_unix.load(Ordering::Acquire);
                let seconds_since_last_attempt = if last_attempt == 0 {
                    None
                } else {
                    Some(now.saturating_sub(last_attempt))
                };
                let meta = entry.meta.lock();
                let last_error = if state == RootHealthState::Degraded {
                    Some((meta.last_error_kind, meta.last_error_msg.clone()))
                } else {
                    None
                };
                RootHealth {
                    root,
                    state,
                    seconds_since_last_attempt,
                    rejected_count: meta.rejected_count,
                    last_error,
                }
            })
            .collect()
    }
}

fn contains_placeholder(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '{' || (ch == '%' && chars.next() != Some('%')) {
            return true;
        }
    }
    false
}

/// Synchronous writability probe for the startup probe and for
/// [`crate::downloader::DownloadManager::probe_output_root`].
///
/// Probes the destination if it exists, otherwise its nearest existing ancestor
/// within the same gate root. Recording startup creates missing subdirectories;
/// an offline streamer's absent directory does not make its storage unwritable.
/// Missing gate roots and dangling symlinks still fail instead of falling back
/// to a different root. No recording directories are created by this probe.
///
/// Creates a temporary file with restrictive permissions and removes it on drop.
/// Returns the underlying `io::Error` so the gate can classify the failure.
///
/// Kept separate from `OutputRootGate::record_failure` so the gate itself
/// stays ignorant of how failures are discovered — it just accepts an
/// `io::Error` from any caller.
pub fn probe_root_writable(output_dir: &Path, gate: &OutputRootGate) -> std::io::Result<()> {
    let gate_root = gate.resolve_path(output_dir);
    let mut probe_dir = output_dir;
    let meta = loop {
        match std::fs::metadata(probe_dir) {
            Ok(meta) => break meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // A dangling symlink also returns NotFound from metadata, but is
                // a broken destination, not a directory recording startup can create.
                match std::fs::symlink_metadata(probe_dir) {
                    Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => {}
                    Ok(_) => return Err(error),
                    Err(error) => return Err(error),
                }
                let Some(parent) = probe_dir
                    .parent()
                    .filter(|parent| gate.resolve_path(parent) == gate_root)
                else {
                    return Err(error);
                };
                probe_dir = parent;
            }
            Err(error) => return Err(error),
        }
    };
    if !meta.is_dir() {
        return Err(std::io::Error::other(format!(
            "output path {} is not a directory",
            probe_dir.display()
        )));
    }

    // tempfile::Builder::tempfile_in uses O_EXCL + restrictive mode by
    // default on Unix, which is what we want: no symlink/TOCTOU window
    // and no leftover probe file even if the process is killed.
    let mut file = tempfile::Builder::new()
        .prefix(".rust-srec-probe-")
        .tempfile_in(probe_dir)?;
    std::io::Write::write_all(&mut file, b"")?;
    // `file` drops here and the tempfile crate unlinks it.
    Ok(())
}

/// Keeps whole concrete components, including a final static directory without a slash.
pub(crate) fn concrete_template_prefix(template: &str) -> PathBuf {
    let prefix: PathBuf = Path::new(template)
        .components()
        .take_while(|part| !contains_placeholder(Path::new(part.as_os_str())))
        .collect();
    PathBuf::from(prefix.to_string_lossy().replace("%%", "%"))
}

/// Check whether `folder` (which may contain template placeholders such as
/// `{platform}` or `%Y`) sits within `configured_roots`.
///
/// An empty `configured_roots` slice imposes no restriction. Otherwise `folder`
/// must be an absolute path on the host platform (rejecting relative paths and
/// foreign-OS drive/prefix paths), and its normalized concrete prefix must
/// either fall under a configured root or—when the folder contains template
/// placeholders—be an ancestor of one.
pub fn is_within_configured_roots(folder: &str, configured_roots: &[PathBuf]) -> bool {
    if configured_roots.is_empty() {
        return true;
    }
    let path = Path::new(folder);
    if !path.is_absolute() {
        return false;
    }
    let prefix = normalize_root(&concrete_template_prefix(folder));
    let has_placeholder = contains_placeholder(path);
    configured_roots.iter().any(|root| {
        let normalized_root = normalize_root(root);
        prefix.starts_with(&normalized_root)
            || (has_placeholder && normalized_root.starts_with(&prefix))
    })
}

/// Resolve the gate-tracking root for an output directory.
///
/// Strategy:
/// 1. If any path in `configured_roots` is a prefix of `output_dir`, return
///    the longest match (so `/rec/sub` configured wins over `/rec`).
/// 2. Otherwise, fall back to taking the first **two named components** of
///    an absolute path (e.g. `/rec/huya/X/20260415` → `/rec/huya`,
///    `/home/user/recordings/X` → `/home/user`). Two named components is
///    the minimum that handles both the common `/rec/{platform}` layout
///    and the multi-tenant `/home/{user}` layout without accidentally
///    short-circuiting unrelated users at `/home`. Deployments with a
///    single-mount `/rec`-style layout can set
///    `RUST_SREC_OUTPUT_ROOTS=/rec` to get one gate key per mount instead.
/// 3. Relative paths take their first component.
/// 4. Pathological cases (empty, root only) return the input verbatim.
///
/// Always returns a normalized path (no trailing separators, no `.`/`..`).
pub fn resolve_root(output_dir: &Path, configured: &[PathBuf]) -> PathBuf {
    let normalized = normalize_root(output_dir);

    // Configured-prefix match wins.
    if let Some(longest) = configured
        .iter()
        .filter(|c| normalized.starts_with(c))
        .max_by_key(|c| c.components().count())
    {
        return longest.clone();
    }

    // Fallback heuristic.
    let components: Vec<Component> = normalized.components().collect();
    if components.is_empty() {
        return normalized;
    }

    let take = match components[0] {
        // Absolute path: take RootDir + first 2 named components when available
        Component::RootDir => 3.min(components.len()),
        // Windows prefix: similar idea
        Component::Prefix(_) => 3.min(components.len()),
        // Relative path: take first component
        _ => 1.min(components.len()),
    };

    components.iter().take(take).collect()
}

/// Lexically normalize a path for use as a stable [`OutputRootGate`] map key.
///
/// - Strips trailing separators.
/// - Resolves `.` segments by skipping them.
/// - Resolves `..` segments lexically (without touching the filesystem).
///
/// Does NOT call [`std::fs::canonicalize`] because that requires the path to
/// exist on disk, which is exactly the condition the gate is designed to
/// guard against. Lexical normalization is enough to make `/rec`, `/rec/`,
/// `/rec/./`, and `/rec/a/..` all hash to the same key.
pub fn normalize_root(path: &Path) -> PathBuf {
    let mut out: Vec<Component> = Vec::with_capacity(path.components().count());
    for component in path.components() {
        match component {
            Component::CurDir => {
                // Skip `.`
            }
            Component::ParentDir => {
                // Pop the previous Normal component if any (lexical `..`).
                if matches!(out.last(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    if out.is_empty() {
        return PathBuf::from(".");
    }
    out.iter().collect()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::atomic::Ordering as AtomOrd;

    fn no_op_hook() -> RecoveryHook {
        Arc::new(|_root: &Path| {})
    }

    fn make_gate(cooldown_secs: u64) -> Arc<OutputRootGate> {
        OutputRootGate::new(
            None,
            no_op_hook(),
            vec![],
            Duration::from_secs(cooldown_secs),
        )
    }

    fn enoent() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "no such directory")
    }

    // ---------- normalize_root ----------

    #[test]
    fn normalize_root_collisions() {
        let canonical = normalize_root(Path::new("/rec"));
        for input in ["/rec", "/rec/", "/rec/.", "/rec/./", "/rec/a/.."] {
            assert_eq!(
                normalize_root(Path::new(input)),
                canonical,
                "input {} should normalize to {:?}",
                input,
                canonical
            );
        }
    }

    // ---------- resolve_root ----------

    #[test]
    fn resolve_root_prefers_the_longest_configured_root_then_two_components() {
        let configured = vec![PathBuf::from("/rec"), PathBuf::from("/rec/sub")];
        assert_eq!(
            resolve_root(Path::new("/rec/sub/X"), &configured),
            PathBuf::from("/rec/sub")
        );

        let r = resolve_root(Path::new("/home/user/recordings/X/20260415"), &[]);
        // Critically NOT /home alone — that would short-circuit other users.
        assert!(r.starts_with("/home/user"), "got: {:?}", r);
    }

    // ---------- check / record_failure / mark_healthy ----------

    #[tokio::test]
    async fn a_failure_blocks_its_own_root_only() {
        let gate = make_gate(30);
        gate.record_failure(Path::new("/rec/huya/X"), &enoent());
        // Subsequent check on the same root, before cooldown, must be blocked.
        let err = gate
            .check(Path::new("/rec/huya/Y"))
            .expect_err("should be blocked");
        assert_eq!(err.kind, IoErrorKindSer::NotFound);
        // Path could be /rec or /rec/huya depending on heuristic; both are valid
        // as long as the second streamer's check resolves to the same root.
        // Normalize separators so the assertion works on Windows (which renders
        // the joined components with backslashes).
        let root_str = err.root.to_string_lossy().replace('\\', "/");
        assert!(
            root_str == "/rec" || root_str == "/rec/huya",
            "unexpected root: {}",
            root_str
        );
        // A path under a different root is unaffected.
        assert!(gate.check(Path::new("/data/twitch/Y")).is_ok());
    }

    #[tokio::test]
    async fn cooldown_elapsed_allows_exactly_one_caller_through() {
        let gate = make_gate(1);
        gate.record_failure(Path::new("/rec/X"), &enoent());
        let last = gate
            .roots
            .iter()
            .next()
            .unwrap()
            .last_attempt_unix
            .load(AtomOrd::Acquire);
        assert!(gate.check_with_clock(Path::new("/rec/X"), || last).is_err());
        let first = gate.check_with_clock(Path::new("/rec/X"), || last + 1);
        let second = gate.check_with_clock(Path::new("/rec/X"), || last + 1);
        let third = gate.check_with_clock(Path::new("/rec/X"), || last + 1);
        let oks = [&first, &second, &third]
            .iter()
            .filter(|r| r.is_ok())
            .count();
        assert_eq!(
            oks, 1,
            "exactly one caller must win the probe slot per cooldown window"
        );
        assert!(
            gate.check_with_clock(Path::new("/rec/X"), || last + 2)
                .is_ok()
        );
    }

    #[tokio::test]
    async fn single_flight_only_one_caller_wins_concurrent_cas() {
        let gate = make_gate(1);
        gate.record_failure(Path::new("/rec/X"), &enoent());
        let probe_time = gate
            .roots
            .iter()
            .next()
            .unwrap()
            .last_attempt_unix
            .load(AtomOrd::Acquire)
            + 1;
        let barrier = std::sync::Barrier::new(8);
        // Real threads race at one observed time; scheduling delays cannot open
        // another cooldown window and admit a second legitimate probe.
        let allowed: usize = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let gate = &gate;
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        usize::from(
                            gate.check_with_clock(Path::new("/rec/X"), || probe_time)
                                .is_ok(),
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .sum()
        });
        assert_eq!(
            allowed, 1,
            "exactly one caller must win the probe slot per cooldown window, got {}",
            allowed
        );
    }
}
