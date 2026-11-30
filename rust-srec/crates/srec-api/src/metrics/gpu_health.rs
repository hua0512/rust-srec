//! GPU health monitor.
//!
//! Background poller that monitors NVIDIA GPUs (`nvidia-smi`) and Linux DRI
//! render nodes (`/dev/dri/renderD*`, covering Intel and AMD GPUs) on a
//! configurable cadence, exposing a single `gpu` [`ComponentHealth`] entry
//! through [`HealthChecker`](crate::metrics::HealthChecker).
//!
//! For NVIDIA containers, this surfaces the well-known **NVIDIA Container
//! Toolkit + cgroup-v2 reconciliation** failure pattern: the host's
//! `systemd` reloads the device cgroup (often during a Docker daemon
//! reload or `nvidia-ctk` reconfigure) and silently strips the running
//! container's GPU access. `/dev/nvidia*` nodes remain visible inside the
//! namespace, so the container *looks* fine, but the next `cuInit()` call
//! returns `CUDA_ERROR_NO_DEVICE` and NVML reports
//! `Failed to initialize NVML: Unknown Error`.
//!
//! For Linux Intel/AMD GPUs, each discovered `/dev/dri/renderD*` node is
//! opened read-write on every tick (matching `libva-drm` / oneVPL / Vulkan),
//! catching missing `video`/`render` group permissions, revoked device
//! cgroups, or detached render nodes without requiring extra userspace CLI
//! tools such as `vainfo`.
//!
//! The monitor mirrors the architecture of the output-root write gate
//! ([`srec_recorder::downloader::OutputRootGate`]):
//!
//! - Lock-free `AtomicU8` for the `Healthy` / `Unhealthy` / `Unknown` state
//!   so transition detection is a single `compare_exchange`.
//! - `ArcSwap<GpuSnapshot>` for the rich snapshot. Reads on the
//!   `/api/health` hot path are an `Arc::clone` plus a cheap struct copy
//!   of the pre-built [`ComponentHealth`] — no formatting and no
//!   allocation in the read path.
//! - `Weak<NotificationService>` so the monitor never extends the
//!   service's lifetime and there are no `Arc` cycles.
//! - One [`tokio::spawn`]'d probe loop, supervised by a
//!   [`tokio_util::sync::CancellationToken`], idle 99% of the time.
//!
//! Notification semantics intentionally match `OutputPathInaccessible`: a
//! single [`NotificationEvent::GpuUnavailable`] dispatch on the
//! `Healthy → Unhealthy` transition; recovery is silent.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use arc_swap::ArcSwap;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::metrics::{ComponentHealth, HealthStatus};
use crate::notification::{NotificationEvent, NotificationService};

/// Each probe call is bounded by this timeout.
const PROBE_TIMEOUT_SECS: u64 = 5;
/// Timeout for the first probe after startup. With persistence mode off,
/// the first NVML initialisation on an idle GPU can take several seconds,
/// which should not be reported as an outage.
const FIRST_PROBE_TIMEOUT_SECS: u64 = 15;
/// Truncation cap for stderr/stdout captured into the snapshot. Keeps the
/// snapshot footprint bounded if `nvidia-smi` ever emits a long error.
const MAX_DIAG_CHARS: usize = 256;
/// Minimum probe interval. Sub-second polling is rejected because each
/// probe is a `nvidia-smi` fork+exec (~50–200 ms).
const MIN_INTERVAL_SECS: u64 = 1;
/// Default probe interval. Matches
/// [`srec_recorder::downloader::DEFAULT_GATE_COOLDOWN_SECS`] so operators only
/// need to remember one cadence.
pub const DEFAULT_PROBE_INTERVAL_SECS: u64 = 30;
/// Component name used in `/api/health`. Must match the frontend
/// formatter (`formatComponentName('gpu')`).
const COMPONENT_NAME: &str = "gpu";

/// Stable string identifiers for GPU probe failure modes.
///
/// The `as_str` values are used as i18n discriminator keys
/// (`notification.gpu_unavailable.description.<kind>`) and as the
/// `kind=` field in tracing logs. Adding a variant requires adding the
/// matching key to `rust-srec/crates/srec-notify/locales/{en,zh-CN}.yml`
/// and a branch to `description_in()` in `srec-notify`'s `events/render.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuErrorKind {
    /// `Failed to initialize NVML: Unknown Error` — the cgroup-wipe
    /// signature described in the module docs.
    NvmlUnknownError,
    /// `Driver/library version mismatch` — host driver was upgraded
    /// without restarting `nvidia-uvm` or the container.
    DriverMismatch,
    /// `No devices were found` / `No CUDA-capable device is detected`.
    NoDevice,
    /// Our `PROBE_TIMEOUT_SECS` timeout fired before `nvidia-smi`
    /// returned. Often indicates a hung NVML call.
    TimedOut,
    /// `nvidia-smi` not found at exec time. Defensive: registration
    /// gates on a startup probe, but the binary could disappear later.
    NotInstalled,
    /// Opening a Linux `/dev/dri/renderD*` node failed with `EACCES`/`EPERM`
    /// (missing `video`/`render` group permissions or revoked device cgroup).
    DriPermissionDenied,
    /// A Linux `/dev/dri/renderD*` node is missing, detached, or returned an
    /// open error.
    DriUnavailable,
    /// Catch-all.
    Other,
}

impl GpuErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NvmlUnknownError => "nvml_unknown_error",
            Self::DriverMismatch => "driver_mismatch",
            Self::NoDevice => "no_device",
            Self::TimedOut => "timed_out",
            Self::NotInstalled => "not_installed",
            Self::DriPermissionDenied => "dri_permission_denied",
            Self::DriUnavailable => "dri_unavailable",
            Self::Other => "other",
        }
    }

    /// Classify a failed probe based on its stderr text.
    fn classify(stderr: &str) -> Self {
        if stderr.contains("Failed to initialize NVML: Unknown Error") {
            Self::NvmlUnknownError
        } else if stderr.contains("Driver/library version mismatch") {
            Self::DriverMismatch
        } else if stderr.contains("No devices were found")
            || stderr.contains("No CUDA-capable device")
            || stderr.contains("no CUDA-capable device is detected")
        {
            Self::NoDevice
        } else {
            Self::Other
        }
    }
}

/// State value stored in the `AtomicU8`. Numeric encoding is stable; do
/// not reorder or insert in the middle.
const STATE_UNKNOWN: u8 = 0;
const STATE_HEALTHY: u8 = 1;
const STATE_UNHEALTHY: u8 = 2;

/// Failure metadata threaded into the snapshot when the state is
/// [`HealthStatus::Unhealthy`]. Kept separate from the human-readable
/// `ComponentHealth::message` so the notification dispatcher can read
/// the kind directly without parsing the message string.
///
/// Module-private: the only consumer is [`GpuHealthMonitor::spawn_notification`].
#[derive(Debug, Clone)]
struct GpuFailure {
    kind: GpuErrorKind,
    /// Truncated diagnostic line for the operator. Bounded by
    /// [`MAX_DIAG_CHARS`].
    message: String,
}

/// Pre-built snapshot returned to the `/api/health` hot path. Cheap to
/// clone via [`Arc`].
#[derive(Debug, Clone)]
pub struct GpuSnapshot {
    /// Ready-to-clone component health entry. Allocated **once per
    /// probe** (every 30 s by default), then cloned on every
    /// `/api/health` read (every 10 s) — no formatting or allocation
    /// happens in the read path.
    pub health: ComponentHealth,
    /// Present iff the snapshot represents an unhealthy state.
    /// Module-private: read only by `spawn_notification`.
    failure: Option<GpuFailure>,
}

impl GpuSnapshot {
    fn unknown() -> Self {
        Self {
            health: ComponentHealth {
                name: COMPONENT_NAME.to_string(),
                status: HealthStatus::Unknown,
                message: Some("GPU health probe has not run yet".to_string()),
                last_check: None,
                check_duration_ms: None,
                disk: None,
            },
            failure: None,
        }
    }
}

/// A discovered Linux Direct Rendering Infrastructure (DRI) render node.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DriNode {
    path: PathBuf,
    label: String,
}

/// Background poller. Construct via [`GpuHealthMonitor::detect`] and
/// drive with [`GpuHealthMonitor::start`].
pub struct GpuHealthMonitor {
    interval_secs: AtomicU64,
    state: AtomicU8,
    snapshot: ArcSwap<GpuSnapshot>,
    notification_service: Weak<NotificationService>,
    probe_nvidia: bool,
    dri_nodes: Vec<DriNode>,
}

impl GpuHealthMonitor {
    /// Returns `Some(monitor)` when `nvidia-smi` is on `$PATH` or at least one
    /// Linux DRI render node (`/dev/dri/renderD*`) is present. Callers should
    /// skip registration when this returns `None`.
    ///
    /// Presence is the only gate: whether the driver or render node actually
    /// opens is left to the probe loop, which reports a failing, slow, or
    /// permission-denied device as an `Unhealthy` component instead of hiding
    /// it. Health probes are frozen when the checker starts, so a GPU rejected
    /// here can never surface later; a cold NVML initialisation (persistence
    /// mode off, idle GPU, container still starting) can take several seconds
    /// and must not be mistaken for "no GPU".
    ///
    /// Detection performs only lightweight `$PATH` `stat()` calls and (on
    /// Linux) a `/dev/dri` directory scan, so CPU-only hosts never pay for a
    /// process spawn.
    pub fn detect(
        notification_service: Weak<NotificationService>,
        initial_interval_secs: u64,
    ) -> Option<Arc<Self>> {
        let probe_nvidia = binary_on_path("nvidia-smi");
        if !probe_nvidia && nvidia_device_present() {
            // Device nodes without the userspace tools is the signature of a
            // container started with an NVIDIA GPU but without the `utility`
            // driver capability (NVIDIA Container Toolkit legacy mode), which
            // also omits NVML.
            info!(
                "GpuHealthMonitor: /dev/nvidiactl exists but nvidia-smi is not on PATH; \
                 NVIDIA GPU health is not monitored. In Docker, request the `utility` and \
                 `compute` capabilities alongside `video`"
            );
        }

        // Skip proprietary `nvidia-drm` DRI nodes when `nvidia-smi` is already
        // monitoring NVIDIA GPUs so dual-GPU hosts (e.g. Intel iGPU + NVIDIA
        // dGPU) report each GPU once.
        let dri_nodes = discover_dri_nodes(probe_nvidia);

        if !probe_nvidia && dri_nodes.is_empty() {
            debug!(
                "GpuHealthMonitor: no nvidia-smi on PATH and no Linux DRI render nodes found, skipping registration"
            );
            return None;
        }

        let interval = initial_interval_secs.max(MIN_INTERVAL_SECS);
        Some(Arc::new(Self {
            interval_secs: AtomicU64::new(interval),
            state: AtomicU8::new(STATE_UNKNOWN),
            snapshot: ArcSwap::from_pointee(GpuSnapshot::unknown()),
            notification_service,
            probe_nvidia,
            dri_nodes,
        }))
    }

    /// Update the probe interval. The change applies on the next tick;
    /// no restart required. Sub-second values are clamped to
    /// `MIN_INTERVAL_SECS`.
    pub fn set_interval(&self, secs: u64) {
        let clamped = secs.max(MIN_INTERVAL_SECS);
        let prev = self.interval_secs.swap(clamped, Ordering::AcqRel);
        if prev != clamped {
            info!(
                previous = prev,
                next = clamped,
                "GpuHealthMonitor: probe interval updated"
            );
        }
    }

    /// Cheap snapshot read for the [`crate::metrics::HealthChecker`]
    /// closure. One `Arc::clone`; no allocation.
    pub fn snapshot(&self) -> Arc<GpuSnapshot> {
        self.snapshot.load_full()
    }

    /// Spawn the probe loop. Returns the [`JoinHandle`]; cancellation is
    /// driven by the supplied [`CancellationToken`].
    pub fn start(self: &Arc<Self>, cancel: CancellationToken) -> JoinHandle<()> {
        let monitor = Arc::clone(self);
        tokio::spawn(async move {
            // First probe immediately so /api/health is populated within
            // seconds of startup, not 30 s later.
            monitor
                .probe_once(Duration::from_secs(FIRST_PROBE_TIMEOUT_SECS))
                .await;

            let mut last_interval = monitor.interval_secs.load(Ordering::Acquire);
            let mut ticker = build_interval(last_interval);

            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        debug!("GpuHealthMonitor: cancellation token fired, exiting probe loop");
                        return;
                    }
                    _ = ticker.tick() => {
                        let current = monitor.interval_secs.load(Ordering::Acquire);
                        if current != last_interval {
                            ticker = build_interval(current);
                            last_interval = current;
                        }
                        monitor
                            .probe_once(Duration::from_secs(PROBE_TIMEOUT_SECS))
                            .await;
                    }
                }
            }
        })
    }

    async fn probe_once(self: &Arc<Self>, timeout: Duration) {
        let (new_state, snapshot) = self.run_probe(timeout).await;
        // Swap the snapshot before the state flip so any concurrent
        // /api/health read sees the new payload alongside the old state at
        // worst — never the new state with a stale payload.
        self.snapshot.store(Arc::new(snapshot));
        let prev_state = self.state.swap(new_state, Ordering::AcqRel);
        if prev_state == STATE_HEALTHY && new_state == STATE_UNHEALTHY {
            self.spawn_notification();
        } else if prev_state == STATE_UNKNOWN && new_state == STATE_UNHEALTHY {
            // No notification: there was no healthy state to lose. Log so
            // a GPU that never comes up is diagnosable without debug logs.
            warn!(
                detail = self
                    .snapshot()
                    .health
                    .message
                    .as_deref()
                    .unwrap_or_default(),
                "GpuHealthMonitor: initial GPU probe failed"
            );
        } else if prev_state == STATE_UNHEALTHY && new_state == STATE_HEALTHY {
            info!("GpuHealthMonitor: GPU recovered (Unhealthy -> Healthy)");
        }
    }

    async fn run_probe(&self, timeout: Duration) -> (u8, GpuSnapshot) {
        let started = std::time::Instant::now();
        let mut healthy_summaries: Vec<String> = Vec::new();
        let mut first_failure: Option<(GpuFailure, String)> = None;

        if self.probe_nvidia {
            match probe_nvidia_smi(timeout).await {
                Ok(summary) => healthy_summaries.push(summary),
                Err(failure) => {
                    first_failure = Some(failure);
                }
            }
        }

        if !self.dri_nodes.is_empty() {
            match probe_dri_nodes(&self.dri_nodes, timeout).await {
                Ok(summaries) => healthy_summaries.extend(summaries),
                Err(failure) => {
                    if first_failure.is_none() {
                        first_failure = Some(failure);
                    }
                }
            }
        }

        let now = Some(jiff::Timestamp::now().to_string());
        let dur_ms = Some(started.elapsed().as_millis() as u64);

        let build_health = |status, message: String| ComponentHealth {
            name: COMPONENT_NAME.to_string(),
            status,
            message: Some(message),
            last_check: now.clone(),
            check_duration_ms: dur_ms,
            disk: None,
        };

        if let Some((failure, mut detail)) = first_failure {
            if !healthy_summaries.is_empty() {
                detail.push_str("; healthy: ");
                detail.push_str(&healthy_summaries.join("; "));
            }
            return (
                STATE_UNHEALTHY,
                GpuSnapshot {
                    health: build_health(
                        HealthStatus::Unhealthy,
                        truncate(&detail, MAX_DIAG_CHARS),
                    ),
                    failure: Some(failure),
                },
            );
        }

        let summary = if healthy_summaries.is_empty() {
            "GPU healthy (no devices reported)".to_string()
        } else {
            healthy_summaries.join("; ")
        };
        (
            STATE_HEALTHY,
            GpuSnapshot {
                health: build_health(HealthStatus::Healthy, truncate(&summary, MAX_DIAG_CHARS)),
                failure: None,
            },
        )
    }

    fn spawn_notification(self: &Arc<Self>) {
        let weak = self.notification_service.clone();
        // Read the failure metadata from the snapshot we just wrote.
        // probe_once() always populates `failure` before flipping the
        // state to Unhealthy, so this `expect` is structurally sound; an
        // empty failure here would be a programming error.
        let failure = self
            .snapshot()
            .failure
            .clone()
            .expect("Unhealthy state requires a populated failure field");

        // Fire-and-forget. Notification delivery must never block the
        // probe loop or the download path; failures are logged at WARN
        // (matches OutputRootGate::spawn_notification).
        tokio::spawn(async move {
            let Some(service) = weak.upgrade() else {
                debug!("NotificationService dropped before GpuUnavailable notification could fire");
                return;
            };
            let event = NotificationEvent::GpuUnavailable {
                error_kind: failure.kind.as_str().to_string(),
                message: failure.message.clone(),
                timestamp: jiff::Timestamp::now(),
            };
            if let Err(e) = service.notify(event).await {
                warn!(
                    error = %e,
                    kind = failure.kind.as_str(),
                    "Failed to dispatch GpuUnavailable notification (non-fatal)"
                );
            }
        });
    }
}

/// Probe NVIDIA GPUs via `nvidia-smi`.
async fn probe_nvidia_smi(timeout: Duration) -> Result<String, (GpuFailure, String)> {
    let exec = tokio::time::timeout(
        timeout,
        process_utils::tokio_command("nvidia-smi")
            .args([
                "--query-gpu=name,driver_version,utilization.gpu,memory.used,memory.total,temperature.gpu",
                "--format=csv,noheader,nounits",
            ])
            .kill_on_drop(true)
            .output(),
    )
    .await;

    match exec {
        Err(_) => {
            let kind = GpuErrorKind::TimedOut;
            let detail = format!("GPU probe timed out after {}s", timeout.as_secs());
            Err((
                GpuFailure {
                    kind,
                    message: detail.clone(),
                },
                format!("{detail} (kind={})", kind.as_str()),
            ))
        }
        Ok(Err(e)) => {
            let kind = if e.kind() == std::io::ErrorKind::NotFound {
                GpuErrorKind::NotInstalled
            } else {
                GpuErrorKind::Other
            };
            let detail = truncate(&e.to_string(), MAX_DIAG_CHARS);
            Err((
                GpuFailure {
                    kind,
                    message: detail.clone(),
                },
                format!(
                    "GPU probe failed to spawn (kind={}): {detail}",
                    kind.as_str()
                ),
            ))
        }
        Ok(Ok(out)) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let summary = stdout
                .lines()
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "GPU healthy (no devices reported)".to_string());
            Ok(truncate(&summary, MAX_DIAG_CHARS))
        }
        Ok(Ok(out)) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let kind = GpuErrorKind::classify(&stderr);
            let detail = truncate(&stderr, MAX_DIAG_CHARS);
            Err((
                GpuFailure {
                    kind,
                    message: detail.clone(),
                },
                format!("GPU probe failed (kind={}): {detail}", kind.as_str()),
            ))
        }
    }
}

/// Probe discovered Linux DRI render nodes by opening each node read-write on
/// a blocking worker thread, bounded by `timeout`.
async fn probe_dri_nodes(
    nodes: &[DriNode],
    timeout: Duration,
) -> Result<Vec<String>, (GpuFailure, String)> {
    let owned = nodes.to_vec();
    match tokio::time::timeout(
        timeout,
        tokio::task::spawn_blocking(move || probe_dri_nodes_blocking(&owned)),
    )
    .await
    {
        Err(_) => {
            let kind = GpuErrorKind::TimedOut;
            let detail = format!("DRI GPU probe timed out after {}s", timeout.as_secs());
            Err((
                GpuFailure {
                    kind,
                    message: detail.clone(),
                },
                format!("{detail} (kind={})", kind.as_str()),
            ))
        }
        Ok(Err(join_err)) => {
            let kind = GpuErrorKind::Other;
            let detail = truncate(&join_err.to_string(), MAX_DIAG_CHARS);
            Err((
                GpuFailure {
                    kind,
                    message: detail.clone(),
                },
                format!(
                    "DRI GPU probe task failed (kind={}): {detail}",
                    kind.as_str()
                ),
            ))
        }
        Ok(Ok(result)) => result,
    }
}

fn probe_dri_nodes_blocking(nodes: &[DriNode]) -> Result<Vec<String>, (GpuFailure, String)> {
    let mut healthy = Vec::with_capacity(nodes.len());
    let mut failures: Vec<(GpuErrorKind, String)> = Vec::new();

    for node in nodes {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&node.path)
        {
            Ok(_file) => {
                healthy.push(format!("{}: {}", node.label, node.path.display()));
            }
            Err(err) => {
                let kind = if err.kind() == std::io::ErrorKind::PermissionDenied {
                    GpuErrorKind::DriPermissionDenied
                } else {
                    GpuErrorKind::DriUnavailable
                };
                failures.push((
                    kind,
                    format!("{} ({}): {err}", node.path.display(), node.label),
                ));
            }
        }
    }

    if failures.is_empty() {
        return Ok(healthy);
    }

    // Prefer `DriPermissionDenied` if any node failed due to permissions so
    // the notification includes the `video`/`render` group guidance.
    let kind = failures
        .iter()
        .find(|(k, _)| *k == GpuErrorKind::DriPermissionDenied)
        .map(|(k, _)| *k)
        .unwrap_or(failures[0].0);
    let detail = truncate(
        &failures
            .iter()
            .map(|(_, msg)| msg.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        MAX_DIAG_CHARS,
    );
    let mut summary = format!("DRI GPU probe failed (kind={}): {detail}", kind.as_str());
    if !healthy.is_empty() {
        summary.push_str("; healthy: ");
        summary.push_str(&healthy.join("; "));
    }
    Err((
        GpuFailure {
            kind,
            message: detail,
        },
        summary,
    ))
}

/// Discover Linux DRI render nodes under `/dev/dri/renderD*` with optional
/// vendor/driver labels read from `/sys/class/drm/<node>/device/`.
#[cfg(target_os = "linux")]
fn discover_dri_nodes(exclude_nvidia_drm: bool) -> Vec<DriNode> {
    discover_dri_nodes_in(
        Path::new("/dev/dri"),
        Path::new("/sys/class/drm"),
        exclude_nvidia_drm,
    )
}

#[cfg(not(target_os = "linux"))]
fn discover_dri_nodes(_exclude_nvidia_drm: bool) -> Vec<DriNode> {
    Vec::new()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn discover_dri_nodes_in(
    dev_dri_dir: &Path,
    sys_drm_dir: &Path,
    exclude_nvidia_drm: bool,
) -> Vec<DriNode> {
    let Ok(entries) = std::fs::read_dir(dev_dri_dir) else {
        return Vec::new();
    };

    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.starts_with("renderD").then_some(name)
        })
        .collect();
    names.sort();

    let mut nodes = Vec::new();
    for name in names {
        let device_dir = sys_drm_dir.join(&name).join("device");
        let vendor = std::fs::read_to_string(device_dir.join("vendor")).ok();
        let uevent = std::fs::read_to_string(device_dir.join("uevent")).ok();
        let driver = uevent.as_deref().and_then(parse_uevent_driver);

        if exclude_nvidia_drm && is_nvidia_drm_node(vendor.as_deref(), driver) {
            continue;
        }

        nodes.push(DriNode {
            path: dev_dri_dir.join(&name),
            label: format_dri_label(vendor.as_deref(), driver),
        });
    }
    nodes
}

fn parse_uevent_driver(uevent: &str) -> Option<&str> {
    uevent
        .lines()
        .find_map(|line| line.strip_prefix("DRIVER="))
        .map(str::trim)
        .filter(|driver| !driver.is_empty())
}

fn is_nvidia_drm_node(vendor: Option<&str>, driver: Option<&str>) -> bool {
    if let Some(driver) = driver {
        return matches!(driver, "nvidia" | "nvidia-drm");
    }
    vendor
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("0x10de"))
}

fn format_dri_label(vendor: Option<&str>, driver: Option<&str>) -> String {
    let vendor_name = vendor.map(str::trim).and_then(|id| {
        if id.eq_ignore_ascii_case("0x8086") {
            Some("Intel")
        } else if id.eq_ignore_ascii_case("0x1002") {
            Some("AMD")
        } else if id.eq_ignore_ascii_case("0x10de") {
            Some("NVIDIA")
        } else {
            None
        }
    });
    match (vendor_name, driver) {
        (Some(v), Some(d)) => format!("{v} ({d})"),
        (Some(v), None) => v.to_string(),
        (None, Some(d)) => format!("DRM ({d})"),
        (None, None) => "DRM".to_string(),
    }
}

/// Walk `$PATH` looking for `name` as an existing executable. Pure
/// `stat()` calls, no fork/exec, so cheap enough to short-circuit
/// `detect()` on hosts without `nvidia-smi` (the no-GPU majority) and
/// avoid paying process-spawn cost for a missing binary on every
/// container start.
///
/// Generic over the binary name so unit tests can exercise it against
/// something always-present (e.g. `cargo` in CI).
fn binary_on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let candidates = executable_candidates(name);
    std::env::split_paths(&path).any(|dir| {
        candidates
            .iter()
            .any(|candidate| dir.join(candidate).is_file())
    })
}

#[cfg(windows)]
fn executable_candidates(name: &str) -> Vec<OsString> {
    if std::path::Path::new(name).extension().is_some() {
        return vec![OsString::from(name)];
    }

    let mut candidates = vec![OsString::from(name)];
    let pathext =
        std::env::var_os("PATHEXT").unwrap_or_else(|| OsString::from(".COM;.EXE;.BAT;.CMD"));
    candidates.extend(
        pathext
            .to_string_lossy()
            .split(';')
            .map(str::trim)
            .filter(|ext| !ext.is_empty())
            .map(|ext| {
                let mut candidate = OsString::from(name);
                candidate.push(ext);
                candidate
            }),
    );
    candidates
}

#[cfg(not(windows))]
fn executable_candidates(name: &str) -> Vec<OsString> {
    vec![OsString::from(name)]
}

/// NVIDIA's control device node, present whenever the kernel driver is
/// loaded and (inside a container) a GPU has been passed through.
fn nvidia_device_present() -> bool {
    cfg!(unix) && std::path::Path::new("/dev/nvidiactl").exists()
}

/// Builds an interval whose first tick occurs after the full period.
///
/// Missed ticks are skipped so a slow probe never queues up a backlog.
fn build_interval(secs: u64) -> tokio::time::Interval {
    let period = Duration::from_secs(secs.max(MIN_INTERVAL_SECS));
    let start = tokio::time::Instant::now() + period;
    let mut ticker = tokio::time::interval_at(start, period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticker
}

/// Trim trailing whitespace (nvidia-smi output ends in `\n`) and clamp
/// to at most `MAX_DIAG_CHARS` so an unbounded driver error can never
/// blow up the snapshot footprint.
fn truncate(s: &str, max: usize) -> String {
    crate::utils::text::truncate_chars(s.trim(), max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_on_path_finds_existing_binary() {
        // `cargo` is always on PATH inside `cargo test`; Windows exposes
        // it as `cargo.exe`, which exercises PATHEXT handling.
        assert!(
            binary_on_path("cargo"),
            "expected `cargo` to be discoverable on $PATH inside cargo test"
        );
    }

    #[test]
    fn discover_dri_nodes_parses_vendors_and_skips_nvidia_drm_when_nvml_active() {
        let dir = tempfile::tempdir().unwrap();
        let dev = dir.path().join("dev");
        let sys = dir.path().join("sys");
        std::fs::create_dir_all(&dev).unwrap();

        // Non-render entries are ignored; render nodes are returned sorted.
        std::fs::write(dev.join("card0"), b"").unwrap();
        for (name, vendor, uevent) in [
            (
                "renderD129",
                "0x1002\n",
                "DRIVER=amdgpu\nPCI_ID=1002:7550\n",
            ),
            ("renderD128", "0x8086\n", "DRIVER=i915\n"),
            ("renderD130", "0x10de\n", "DRIVER=nvidia-drm\n"),
            ("renderD131", "0x10de\n", "DRIVER=nouveau\n"),
        ] {
            std::fs::write(dev.join(name), b"").unwrap();
            let dev_sys = sys.join(name).join("device");
            std::fs::create_dir_all(&dev_sys).unwrap();
            std::fs::write(dev_sys.join("vendor"), vendor).unwrap();
            std::fs::write(dev_sys.join("uevent"), uevent).unwrap();
        }

        let with_nvml = discover_dri_nodes_in(&dev, &sys, true);
        let labels: Vec<(&str, &str)> = with_nvml
            .iter()
            .map(|n| {
                (
                    n.path.file_name().unwrap().to_str().unwrap(),
                    n.label.as_str(),
                )
            })
            .collect();
        assert_eq!(
            labels,
            vec![
                ("renderD128", "Intel (i915)"),
                ("renderD129", "AMD (amdgpu)"),
                ("renderD131", "NVIDIA (nouveau)"),
            ]
        );

        // Without nvidia-smi, proprietary nvidia-drm is also kept.
        let without_nvml = discover_dri_nodes_in(&dev, &sys, false);
        assert_eq!(without_nvml.len(), 4);
    }

    #[test]
    fn probe_dri_nodes_reports_healthy_and_missing_devices() {
        let dir = tempfile::tempdir().unwrap();
        let present = dir.path().join("renderD128");
        std::fs::write(&present, b"").unwrap();

        let ok = probe_dri_nodes_blocking(&[DriNode {
            path: present.clone(),
            label: "Intel (i915)".to_string(),
        }])
        .expect("readable/writable render node should probe healthy");
        assert_eq!(ok, vec![format!("Intel (i915): {}", present.display())]);

        let missing = dir.path().join("renderD129");
        let (failure, detail) = probe_dri_nodes_blocking(&[
            DriNode {
                path: present,
                label: "Intel (i915)".to_string(),
            },
            DriNode {
                path: missing,
                label: "AMD (amdgpu)".to_string(),
            },
        ])
        .expect_err("missing render node must report unhealthy");
        assert_eq!(failure.kind, GpuErrorKind::DriUnavailable);
        assert!(detail.contains("kind=dri_unavailable"), "{detail}");
        assert!(detail.contains("healthy: Intel (i915)"), "{detail}");
    }
}
