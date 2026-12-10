//! Shared output streaming, progress bar tracking, and per-file outcome parsing
//! for `BaiduPCS-Go` and `tickstep/aliyunpan`.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::AsyncRead;
use tokio::process::Command;
use tokio::time::MissedTickBehavior;

use super::super::traits::JobLogSink;
use super::super::utils::{
    CappedLines, CommandMode, CommandOutput, parse_size_to_bytes, parse_speed_to_bytes_per_sec,
    run_logged_command_until,
};
use srec_core::domain::processor::{
    JobLogEntry, JobPhase, JobProgressSnapshot, LogLevel, ProgressKind, ProgressReporter,
    progress_file_name,
};

// Shared markers printed by both BaiduPCS-Go and tickstep/aliyunpan (hardcoded
// constants in upstream Go sources, not localized). `parse_netdisk_upload_outcomes`
// resolves per-file statuses from these because exit codes carry no per-file signal.
/// `[<id>] 加入上传队列: <local path>` — establishes the task-id→file map.
pub(in crate::processors) const MARKER_QUEUED: &str = "加入上传队列: ";
/// `[<id>] 准备上传: <local path>` (BaiduPCS) or `<local> => <remote>` (Aliyunpan).
const MARKER_PREPARING: &str = "准备上传: ";
/// Suffix carrying the final remote path on both success variants.
pub(in crate::processors) const MARKER_REMOTE_PATH: &str = "保存到网盘路径: ";
/// `[<id>] 上传文件成功, 保存到网盘路径: <remote>`.
const MARKER_UPLOAD_SUCCESS: &str = "上传文件成功";
/// `[<id>] 秒传成功, 保存到网盘路径: <remote>` (rapid upload).
const MARKER_RAPID_SUCCESS: &str = "秒传成功";
/// Appears in both terminal failures and retry notices; only terminal without [`MARKER_RETRY`].
const MARKER_UPLOAD_FAILED: &str = "上传文件失败";
/// `[<id>] 上传文件失败, 重试 <n>/<max>` — the CLI's own retry, not terminal.
const MARKER_RETRY: &str = "重试";
/// Benign skip: the remote file already exists (`目标文件已存在, 跳过...`).
const MARKER_EXISTS: &str = "已存在";
/// Benign skip under `--policy rsync`: `目标大小未发生改变, 跳过`.
const MARKER_UNCHANGED: &str = "大小未发生改变";
/// `[0] <path> 文件路径含有非法字符，已跳过!` — never uploaded (permanent failure).
const MARKER_ILLEGAL: &str = "非法字符";
/// `上传结束, 时间: <t>, 总大小: <s>` — the run reached its summary.
const MARKER_FINISHED: &str = "上传结束";
/// `以下文件上传失败:` — header of the terminal failure table.
const MARKER_FAILURE_TABLE: &str = "以下文件上传失败";
/// `未检测到上传的文件.` — nothing was queued.
const MARKER_NO_TASKS: &str = "未检测到上传的文件";

// Aliyunpan-specific output markers (tickstep/aliyunpan v0.4.0
// `internal/command/upload.go` & `internal/functions/panupload/upload_task_unit.go`).
const ALIYUN_MARKER_SKIP_SAME_NAME: &str = "检测到同名文件，跳过上传";
const ALIYUN_MARKER_SKIP_IDENTICAL: &str = "检测到同名文件，文件内容完全一致，无需重复上传";
const ALIYUN_MARKER_RAPID_MISS: &str = "秒传失败";
const ALIYUN_MARKER_UNREADABLE: &str = "文件不可读";
const ALIYUN_MARKER_PAYLOAD_TOO_LARGE: &str = "上传文件的大小超出限制";
const ALIYUN_MARKER_LOCAL_CLOSED: &str = "本地文件读取错误";
const ALIYUN_MARKER_PLUGIN_DENIED: &str = "插件禁止该文件上传";
const ALIYUN_MARKER_EXCLUDED: &str = "排除文件: ";
const ALIYUN_MARKER_RESULT_FAILED: &str = "文件上传结果： 失败！";
const ALIYUN_MARKER_RESULT_FAILED_TIGHT: &str = "文件上传结果：失败！";
const ALIYUN_MARKER_CREATE_TASK_FAILED: &str = "创建上传任务失败";
const ALIYUN_MARKER_MKDIR_FAILED: &str = "创建云盘文件夹失败";
const ALIYUN_MARKER_PART_ORDER_FAILED: &str = "无法修正上传分片乱序的错误";

/// Minimum seconds between progress-bar lines forwarded to the live log sink.
const NETDISK_NOISE_INTERVAL_SECS: u64 = 5;

/// How often an `upload` invocation reports its progress at most.
const UPLOAD_REPORT_INTERVAL: Duration = Duration::from_secs(1);

/// End of the `\r`-redrawn progress bar printed by both BaiduPCS-Go and
/// Aliyunpan. The bar has no trailing newline, so the CLI's next output follows
/// these dots.
pub(in crate::processors) const NETDISK_BAR_END: &str = "............";

/// CLI dialect shared by `BaiduPCS-Go` and `tickstep/aliyunpan`, which share
/// task-ID-prefixed lines, `\r`-redrawn `↑` progress bars, and `上传结束` /
/// `以下文件上传失败` summaries with dialect-specific task wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::processors) enum NetdiskCliDialect {
    BaiduPcs,
    AliyunPan,
}

impl NetdiskCliDialect {
    pub(in crate::processors) fn tool_label(self) -> &'static str {
        match self {
            Self::BaiduPcs => "BaiduPCS-Go",
            Self::AliyunPan => "aliyunpan",
        }
    }

    /// Classify a task line of `upload` output. [`UploadTracker`] feeds every
    /// line through this method once so progress counts and lossless outcome
    /// reconciliation stay in lockstep.
    fn parse_task_line<'a>(self, line: &'a str) -> Option<TaskLine<'a>> {
        let (id, raw_rest) = parse_task_prefix(line)?;
        let rest = match self {
            Self::BaiduPcs => raw_rest,
            Self::AliyunPan => strip_leading_timestamp(raw_rest),
        };
        if let Some(path) = rest.strip_prefix(MARKER_QUEUED) {
            return Some(TaskLine::Named {
                id,
                path: path.trim(),
                started: false,
            });
        }
        if let Some(path) = rest.strip_prefix(MARKER_PREPARING) {
            let local = match self {
                Self::BaiduPcs => path.trim(),
                Self::AliyunPan => path
                    .split_once(" => ")
                    .map(|(local, _)| local)
                    .unwrap_or(path)
                    .trim(),
            };
            return Some(TaskLine::Named {
                id,
                path: local,
                started: true,
            });
        }
        if rest.contains(MARKER_UPLOAD_SUCCESS) || rest.contains(MARKER_RAPID_SUCCESS) {
            let remote = rest
                .split(MARKER_REMOTE_PATH)
                .nth(1)
                .map(str::trim)
                .filter(|path| !path.is_empty());
            return Some(TaskLine::Uploaded { id, remote });
        }

        match self {
            Self::BaiduPcs => {
                if rest.contains(", 跳过") || rest.contains("已跳过") {
                    return Some(if rest.contains(MARKER_ILLEGAL) {
                        TaskLine::IllegalName { reason: rest }
                    } else if rest.contains(MARKER_EXISTS) || rest.contains(MARKER_UNCHANGED) {
                        TaskLine::Skipped { id, reason: rest }
                    } else {
                        TaskLine::Rejected { id, reason: rest }
                    });
                }
                if rest.contains(MARKER_UPLOAD_FAILED) && !rest.contains(MARKER_RETRY) {
                    return Some(TaskLine::Failed { id, reason: rest });
                }
            }
            Self::AliyunPan => {
                if rest.contains(ALIYUN_MARKER_SKIP_SAME_NAME)
                    || rest.contains(ALIYUN_MARKER_SKIP_IDENTICAL)
                {
                    return Some(TaskLine::Skipped { id, reason: rest });
                }
                if rest.contains(ALIYUN_MARKER_UNREADABLE)
                    || rest.contains(ALIYUN_MARKER_PAYLOAD_TOO_LARGE)
                    || rest.contains(ALIYUN_MARKER_LOCAL_CLOSED)
                {
                    return Some(TaskLine::Rejected { id, reason: rest });
                }
                if rest.contains(ALIYUN_MARKER_RAPID_MISS) || rest.contains(MARKER_RETRY) {
                    return None;
                }
                if rest.contains(ALIYUN_MARKER_RESULT_FAILED)
                    || rest.contains(ALIYUN_MARKER_RESULT_FAILED_TIGHT)
                    || rest.contains(MARKER_UPLOAD_FAILED)
                    || rest.contains(ALIYUN_MARKER_CREATE_TASK_FAILED)
                    || rest.contains(ALIYUN_MARKER_MKDIR_FAILED)
                    || rest.contains(ALIYUN_MARKER_PART_ORDER_FAILED)
                {
                    return Some(TaskLine::Failed { id, reason: rest });
                }
            }
        }
        None
    }

    /// Cosmetic log level for the job-log UI. Upload outcome resolution uses
    /// [`UploadTracker`], not these levels.
    fn determine_log_level(self, line: &str) -> LogLevel {
        if self == Self::AliyunPan && line.contains(ALIYUN_MARKER_RAPID_MISS) {
            return LogLevel::Info;
        }
        if line.contains("失败") && line.contains("重试") {
            LogLevel::Warn
        } else if line.contains("失败")
            || line.contains("错误")
            || line.contains("ERROR")
            || (self == Self::AliyunPan && line.contains("panic:"))
        {
            LogLevel::Error
        } else if line.contains("警告") || line.contains("WARNING") {
            LogLevel::Warn
        } else {
            LogLevel::Info
        }
    }
}

/// Strip a leading `YYYY-MM-DD HH:MM:SS ` timestamp printed by `aliyunpan`
/// after its `[<id>]` task prefix.
fn strip_leading_timestamp(s: &str) -> &str {
    let bytes = s.as_bytes();
    if bytes.len() >= 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b' '
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes[19] == b' '
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
        && bytes[11..13].iter().all(u8::is_ascii_digit)
        && bytes[14..16].iter().all(u8::is_ascii_digit)
        && bytes[17..19].iter().all(u8::is_ascii_digit)
    {
        s[20..].trim_start()
    } else {
        s
    }
}

/// Per-file outcomes extracted from one `upload` run's captured logs.
#[derive(Debug, Default)]
pub(in crate::processors) struct UploadOutcomes {
    /// The run printed its `上传结束` summary.
    pub(in crate::processors) finished: bool,
    /// Input → remote path from a success marker (`None` when the marker
    /// carried no readable path).
    pub(in crate::processors) completed: HashMap<String, Option<String>>,
    /// Input → benign-skip reason line (already exists / size unchanged).
    pub(in crate::processors) skipped: HashMap<String, String>,
    /// Input → terminal error line for this run that another attempt may
    /// resolve (a transfer error, a failure-table row).
    pub(in crate::processors) failed: HashMap<String, String>,
    /// Input → error line for a file the CLI will never upload with this
    /// configuration (illegal file name, over size limit, unreadable file, or
    /// exhausted quota). Retrying cannot change the outcome.
    pub(in crate::processors) permanent: HashMap<String, String>,
    /// Success/benign-skip markers whose task ID never mapped to an input.
    pub(in crate::processors) orphan_successes: usize,
    /// Failure markers whose task ID never mapped to an input.
    pub(in crate::processors) orphan_failures: usize,
    /// The `以下文件上传失败` table header appeared.
    pub(in crate::processors) saw_failure_table: bool,
}

/// `[<id>] rest` → `(id, rest)`. IDs are numeric task counters; anything
/// else inside the brackets is not a task prefix.
fn parse_task_prefix(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix('[')?;
    let close = rest.find(']')?;
    let id = rest[..close].trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((id, rest[close + 1..].trim_start()))
}

/// Match a printed path back to one of the job's inputs: exact, then
/// separator-normalized, then by unambiguous file name.
fn match_input<'a>(inputs: &'a [String], printed: &str) -> Option<&'a String> {
    if let Some(exact) = inputs.iter().find(|input| input.as_str() == printed) {
        return Some(exact);
    }
    let normalized = printed.replace('\\', "/");
    if let Some(matched) = inputs
        .iter()
        .find(|input| input.replace('\\', "/") == normalized)
    {
        return Some(matched);
    }
    let printed_name = Path::new(printed).file_name()?;
    let mut candidates = inputs
        .iter()
        .filter(|input| Path::new(input.as_str()).file_name() == Some(printed_name));
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

/// Match an input embedded somewhere in `line` (failure-table rows,
/// illegal-filename lines). Falls back to an unambiguous file name.
fn match_input_by_containment<'a>(inputs: &'a [String], line: &str) -> Option<&'a String> {
    if let Some(direct) = inputs.iter().find(|input| line.contains(input.as_str())) {
        return Some(direct);
    }
    let mut candidates = inputs.iter().filter(|input| {
        Path::new(input.as_str())
            .file_name()
            .is_some_and(|name| line.contains(&*name.to_string_lossy()))
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

#[derive(Debug)]
enum TaskLine<'a> {
    Named {
        id: &'a str,
        path: &'a str,
        started: bool,
    },
    Uploaded {
        id: &'a str,
        remote: Option<&'a str>,
    },
    Skipped {
        id: &'a str,
        reason: &'a str,
    },
    Rejected {
        id: &'a str,
        reason: &'a str,
    },
    IllegalName {
        reason: &'a str,
    },
    Failed {
        id: &'a str,
        reason: &'a str,
    },
}

/// Detect hard OAuth refresh-token failures printed by `aliyunpan` that cannot
/// recover via retry and require fresh browser authorization.
pub(in crate::processors) fn detect_aliyunpan_auth_error(logs: &[JobLogEntry]) -> Option<String> {
    logs.iter().find_map(|entry| {
        let line = entry.message.trim();
        crate::aliyunpan::is_hard_relogin_line(line).then(|| line.to_owned())
    })
}

/// Lossless line-by-line accumulator for per-file upload outcomes and hard
/// authentication errors.
///
/// Fed synchronously by [`UploadTracker::record_line`] before the bounded UI
/// log channel (`try_send`) and `MAX_LOG_ENTRIES` eviction so large chunks
/// never lose task-ID mappings or completion markers.
///
/// Permanent rejections are never downgraded by a subsequent generic failure
/// line or failure-table entry. Conversely, when a task retries internally and
/// succeeds on a later attempt, `Uploaded`/`Skipped` clears the earlier
/// transient `failed` entry.
struct OutcomeAccumulator {
    dialect: NetdiskCliDialect,
    outcomes: UploadOutcomes,
    task_to_input: HashMap<String, String>,
    in_failure_table: bool,
    fatal_auth_error: Option<String>,
}

impl OutcomeAccumulator {
    fn new(dialect: NetdiskCliDialect) -> Self {
        Self {
            dialect,
            outcomes: UploadOutcomes::default(),
            task_to_input: HashMap::new(),
            in_failure_table: false,
            fatal_auth_error: None,
        }
    }

    fn record_line<'a>(&mut self, line: &'a str, inputs: &[String]) -> Option<TaskLine<'a>> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        if self.dialect == NetdiskCliDialect::AliyunPan
            && self.fatal_auth_error.is_none()
            && crate::aliyunpan::is_hard_relogin_line(line)
        {
            self.fatal_auth_error = Some(line.to_owned());
        }
        if line.contains(MARKER_FAILURE_TABLE) {
            self.outcomes.saw_failure_table = true;
            self.in_failure_table = true;
            return None;
        }
        if line.contains(MARKER_FINISHED) {
            self.outcomes.finished = true;
            return None;
        }
        if line.contains(MARKER_NO_TASKS) {
            return None;
        }

        if self.dialect == NetdiskCliDialect::AliyunPan {
            if line.contains(ALIYUN_MARKER_PLUGIN_DENIED) {
                match match_input_by_containment(inputs, line) {
                    Some(input) => {
                        self.outcomes.failed.remove(input);
                        self.outcomes
                            .permanent
                            .insert(input.clone(), line.to_string());
                    }
                    None => self.outcomes.orphan_failures += 1,
                }
                return None;
            }
            if let Some(excluded_path) = line.strip_prefix(ALIYUN_MARKER_EXCLUDED)
                && let Some(input) = match_input(inputs, excluded_path.trim())
            {
                self.outcomes
                    .skipped
                    .insert(input.clone(), line.to_string());
                return None;
            }
        }

        if let Some(task_line) = self.dialect.parse_task_line(line) {
            match &task_line {
                TaskLine::Named { id, path, .. } => {
                    if let Some(input) = match_input(inputs, path) {
                        self.task_to_input.insert((*id).to_string(), input.clone());
                    }
                }
                TaskLine::Uploaded { id, remote } => match self.task_to_input.get(*id) {
                    Some(input) => {
                        self.outcomes.failed.remove(input);
                        self.outcomes
                            .completed
                            .insert(input.clone(), remote.map(str::to_string));
                    }
                    None => self.outcomes.orphan_successes += 1,
                },
                TaskLine::Skipped { id, reason } => match self.task_to_input.get(*id) {
                    Some(input) => {
                        self.outcomes.failed.remove(input);
                        self.outcomes
                            .skipped
                            .insert(input.clone(), (*reason).to_string());
                    }
                    None => self.outcomes.orphan_successes += 1,
                },
                TaskLine::Rejected { id, reason } => match self.task_to_input.get(*id) {
                    Some(input) => {
                        self.outcomes.failed.remove(input);
                        self.outcomes
                            .permanent
                            .insert(input.clone(), (*reason).to_string());
                    }
                    None => self.outcomes.orphan_failures += 1,
                },
                TaskLine::IllegalName { reason } => {
                    match match_input_by_containment(inputs, reason) {
                        Some(input) => {
                            self.outcomes.failed.remove(input);
                            self.outcomes
                                .permanent
                                .insert(input.clone(), (*reason).to_string());
                        }
                        None => self.outcomes.orphan_failures += 1,
                    }
                }
                TaskLine::Failed { id, reason } => match self.task_to_input.get(*id) {
                    Some(input) => {
                        if !self.outcomes.permanent.contains_key(input)
                            && !self.outcomes.completed.contains_key(input)
                            && !self.outcomes.skipped.contains_key(input)
                        {
                            self.outcomes
                                .failed
                                .insert(input.clone(), (*reason).to_string());
                        }
                    }
                    None => self.outcomes.orphan_failures += 1,
                },
            }
            return Some(task_line);
        }

        if self.in_failure_table
            && let Some(input) = match_input_by_containment(inputs, line)
            && !self.outcomes.permanent.contains_key(input)
            && !self.outcomes.completed.contains_key(input)
            && !self.outcomes.skipped.contains_key(input)
        {
            self.outcomes
                .failed
                .entry(input.clone())
                .or_insert_with(|| {
                    format!(
                        "listed in the {} failure table: {line}",
                        self.dialect.tool_label()
                    )
                });
        }
        None
    }
}

/// Resolve per-file outcomes for either [`NetdiskCliDialect`] from a batch of
/// log entries (used by unit tests exercising the outcome parser directly).
#[cfg(test)]
pub(in crate::processors) fn parse_netdisk_upload_outcomes(
    dialect: NetdiskCliDialect,
    logs: &[JobLogEntry],
    inputs: &[String],
) -> UploadOutcomes {
    let mut accumulator = OutcomeAccumulator::new(dialect);
    for entry in logs {
        accumulator.record_line(&entry.message, inputs);
    }
    accumulator.outcomes
}

/// Files and bytes of a job's upload, counted for its progress.
#[derive(Debug, Clone, Copy)]
pub(in crate::processors) struct UploadCounts {
    kind: ProgressKind,
    files_done: u64,
    files_total: u64,
    bytes_done: u64,
    bytes_total: u64,
}

impl UploadCounts {
    pub(in crate::processors) fn empty(kind: ProgressKind) -> Self {
        Self {
            kind,
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
        }
    }

    /// Counts over `inputs`, the files pending when the job started: those in
    /// `uploaded` or `skipped` are done, and those in `rejected`, which the
    /// CLI never uploads, are out of the totals.
    pub(in crate::processors) fn of_job<U, S>(
        kind: ProgressKind,
        inputs: &[String],
        sizes: &HashMap<String, u64>,
        uploaded: &HashMap<String, U>,
        skipped: &HashMap<String, S>,
        rejected: &HashMap<String, String>,
    ) -> Self {
        let mut counts = Self::empty(kind);
        for input in inputs {
            let size = sizes.get(input).copied().unwrap_or(0);
            counts.files_total += 1;
            counts.bytes_total += size;
            if uploaded.contains_key(input) || skipped.contains_key(input) {
                counts.end(size, true);
            } else if rejected.contains_key(input) {
                counts.end(size, false);
            }
        }
        counts
    }

    /// These counts with `bytes` more of the file in progress sent.
    pub(in crate::processors) fn with_in_flight(mut self, bytes: u64) -> Self {
        self.bytes_done += bytes;
        self
    }

    fn end(&mut self, size: u64, in_netdisk: bool) {
        if in_netdisk {
            self.files_done += 1;
            self.bytes_done += size;
        } else {
            self.files_total = self.files_total.saturating_sub(1);
            self.bytes_total = self.bytes_total.saturating_sub(size);
        }
    }

    pub(in crate::processors) fn snapshot(&self) -> JobProgressSnapshot {
        let bytes_done = self.bytes_done.min(self.bytes_total);
        let mut snapshot = JobProgressSnapshot::new(self.kind);
        snapshot.bytes_done = Some(bytes_done);
        snapshot.bytes_total = Some(self.bytes_total);
        snapshot.percent = (self.bytes_total > 0)
            .then(|| (bytes_done as f64 / self.bytes_total as f64 * 100.0) as f32);
        snapshot.files_done = Some(self.files_done);
        snapshot.files_total = Some(self.files_total);
        snapshot
    }
}

struct TaskInFlight {
    id: String,
    bytes_done: u64,
    speed_bytes_per_sec: Option<f64>,
    sending: bool,
}

pub(in crate::processors) struct TrackerState {
    counts: UploadCounts,
    names: HashMap<String, String>,
    in_flight: Vec<TaskInFlight>,
    ended: HashSet<String>,
    changed: bool,
    accumulator: OutcomeAccumulator,
}

impl TrackerState {
    fn new(dialect: NetdiskCliDialect, counts: UploadCounts) -> Self {
        Self {
            counts,
            names: HashMap::new(),
            in_flight: Vec::new(),
            ended: HashSet::new(),
            changed: false,
            accumulator: OutcomeAccumulator::new(dialect),
        }
    }

    fn task(&mut self, id: &str) -> &mut TaskInFlight {
        let index = match self.in_flight.iter().position(|task| task.id == id) {
            Some(index) => index,
            None => {
                self.in_flight.push(TaskInFlight {
                    id: id.to_string(),
                    bytes_done: 0,
                    speed_bytes_per_sec: None,
                    sending: false,
                });
                self.in_flight.len() - 1
            }
        };
        &mut self.in_flight[index]
    }

    fn end_task(&mut self, id: &str) -> Option<String> {
        self.in_flight.retain(|task| task.id != id);
        self.ended.insert(id.to_string());
        self.changed = true;
        self.names.remove(id)
    }

    /// Drop `id` from `in_flight` and ignore stale trailing bar redraws while
    /// keeping `names` in case the CLI reuses the same task ID on internal retry.
    fn fail_task(&mut self, id: &str) {
        self.in_flight.retain(|task| task.id != id);
        self.ended.insert(id.to_string());
        self.changed = true;
    }

    pub(in crate::processors) fn snapshot(&self) -> JobProgressSnapshot {
        let mut counts = self.counts;
        counts.bytes_done += self
            .in_flight
            .iter()
            .map(|task| task.bytes_done)
            .sum::<u64>();
        let mut snapshot = counts.snapshot();
        snapshot.speed_bytes_per_sec = self
            .in_flight
            .iter()
            .filter_map(|task| task.speed_bytes_per_sec)
            .reduce(|sum, speed| sum + speed);
        snapshot.eta_secs = snapshot
            .speed_bytes_per_sec
            .filter(|speed| *speed > 0.0)
            .map(|speed| counts.bytes_total.saturating_sub(counts.bytes_done) as f64 / speed);
        if !self.in_flight.is_empty() && !self.in_flight.iter().any(|task| task.sending) {
            snapshot.phase = Some(JobPhase::Preparing);
        }
        snapshot.current_file = match self.in_flight.as_slice() {
            [task] => self.names.get(&task.id).and_then(progress_file_name),
            _ => None,
        };
        snapshot
    }
}

/// Job-wide progress of one netdisk `upload` invocation, fed by its stdout and
/// stderr readers.
pub(in crate::processors) struct UploadTracker {
    dialect: NetdiskCliDialect,
    reporter: ProgressReporter,
    inputs: Vec<String>,
    sizes: HashMap<String, u64>,
    pub(in crate::processors) state: Mutex<TrackerState>,
}

impl UploadTracker {
    pub(in crate::processors) fn new(
        dialect: NetdiskCliDialect,
        reporter: ProgressReporter,
        counts: UploadCounts,
        inputs: &[String],
        sizes: &HashMap<String, u64>,
    ) -> Self {
        Self {
            dialect,
            reporter,
            inputs: inputs.to_vec(),
            sizes: inputs
                .iter()
                .filter_map(|input| Some((input.clone(), *sizes.get(input)?)))
                .collect(),
            state: Mutex::new(TrackerState::new(dialect, counts)),
        }
    }

    pub(in crate::processors) fn take_outcomes(&self) -> UploadOutcomes {
        std::mem::take(&mut self.state.lock().accumulator.outcomes)
    }

    pub(in crate::processors) fn fatal_auth_error(&self) -> Option<String> {
        self.state.lock().accumulator.fatal_auth_error.clone()
    }

    fn size(&self, input: &str) -> u64 {
        self.sizes.get(input).copied().unwrap_or(0)
    }

    pub(in crate::processors) fn record_bar(
        &self,
        id: &str,
        bytes_done: u64,
        speed_bytes_per_sec: Option<f64>,
    ) {
        let mut state = self.state.lock();
        if state.ended.contains(id) {
            return;
        }
        let task = state.task(id);
        task.bytes_done = bytes_done;
        task.speed_bytes_per_sec = speed_bytes_per_sec;
        task.sending = true;
        state.changed = true;
    }

    pub(in crate::processors) fn record_line(&self, line: &str) {
        let mut state = self.state.lock();
        let Some(task_line) = state.accumulator.record_line(line, &self.inputs) else {
            return;
        };
        match task_line {
            TaskLine::Named { id, path, started } => {
                if let Some(input) = match_input(&self.inputs, path) {
                    state.names.insert(id.to_string(), input.clone());
                }
                if started {
                    if self.dialect == NetdiskCliDialect::AliyunPan {
                        state.ended.remove(id);
                    }
                    if !state.ended.contains(id) {
                        state.task(id);
                        state.changed = true;
                    }
                }
            }
            TaskLine::Uploaded { id, .. } | TaskLine::Skipped { id, .. } => {
                if let Some(input) = state.end_task(id) {
                    state.counts.end(self.size(&input), true);
                }
            }
            TaskLine::Rejected { id, .. } => {
                if let Some(input) = state.end_task(id) {
                    state.counts.end(self.size(&input), false);
                }
            }
            TaskLine::IllegalName { reason } => {
                if let Some(input) = match_input_by_containment(&self.inputs, reason) {
                    state.counts.end(self.size(input), false);
                    state.changed = true;
                }
            }
            TaskLine::Failed { id, .. } => {
                state.fail_task(id);
            }
        }
    }

    /// Run `work`, reporting changed snapshots at most once per
    /// [`UPLOAD_REPORT_INTERVAL`], and once more when it ends.
    pub(in crate::processors) async fn report_while<T>(&self, work: impl Future<Output = T>) -> T {
        let mut ticks = tokio::time::interval_at(
            tokio::time::Instant::now() + UPLOAD_REPORT_INTERVAL,
            UPLOAD_REPORT_INTERVAL,
        );
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        tokio::pin!(work);
        let output = loop {
            tokio::select! {
                output = &mut work => break output,
                _ = ticks.tick() => {
                    let snapshot = {
                        let mut state = self.state.lock();
                        std::mem::take(&mut state.changed).then(|| state.snapshot())
                    };
                    if let Some(snapshot) = snapshot {
                        self.reporter.report(snapshot);
                    }
                }
            }
        };
        let snapshot = {
            let mut state = self.state.lock();
            state.in_flight.clear();
            state.snapshot()
        };
        self.reporter.report(snapshot);
        output
    }
}

fn is_netdisk_progress_noise(line: &str) -> bool {
    line.contains('↑') && line.contains("/s")
}

struct NetdiskBar<'a> {
    task_id: &'a str,
    bytes_done: u64,
    speed_bytes_per_sec: Option<f64>,
}

fn parse_netdisk_progress_line(line: &str) -> Option<NetdiskBar<'_>> {
    let (task_id, bar) = parse_task_prefix(line)?;
    let mut parts = bar.strip_prefix('↑')?.split_whitespace();
    let (done, _total) = parts.next()?.split_once('/')?;
    let speed_bytes_per_sec = parts.next().and_then(|token| {
        // Aliyunpan prints per-task and global speed as `5.00MB/s(12.00MB/s)`.
        let task_speed = token.split('(').next().unwrap_or(token);
        parse_speed_to_bytes_per_sec(task_speed)
    });
    Some(NetdiskBar {
        task_id,
        bytes_done: parse_size_to_bytes(done)?,
        speed_bytes_per_sec,
    })
}

/// Read one BaiduPCS-Go or Aliyunpan output stream to EOF through CR-splitting
/// [`CappedLines`], feeding progress bars and markers to `tracker`.
pub(in crate::processors) async fn consume_netdisk_stream<R: AsyncRead + Unpin>(
    dialect: NetdiskCliDialect,
    reader: R,
    tracker: Option<Arc<UploadTracker>>,
    noise_sink: Option<JobLogSink>,
    tx: tokio::sync::mpsc::Sender<JobLogEntry>,
    dropped_count: Arc<AtomicUsize>,
    overlong_count: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let mut lines = CappedLines::with_cr_splitting(reader, overlong_count);
    let mut last_noise: Option<std::time::Instant> = None;
    while let Some(segment) = lines.next_line().await? {
        let (bar, line) = match segment.split_once(NETDISK_BAR_END) {
            Some((bar, rest)) if is_netdisk_progress_noise(bar) => (Some(bar.trim()), rest.trim()),
            _ if is_netdisk_progress_noise(&segment) => (Some(segment.trim()), ""),
            _ => (None, segment.trim()),
        };
        if let Some(bar) = bar {
            if let Some(tracker) = &tracker
                && let Some(bar) = parse_netdisk_progress_line(bar)
            {
                tracker.record_bar(bar.task_id, bar.bytes_done, bar.speed_bytes_per_sec);
            }
            let now = std::time::Instant::now();
            if last_noise.is_none_or(|prev| {
                now.duration_since(prev).as_secs() >= NETDISK_NOISE_INTERVAL_SECS
            }) {
                last_noise = Some(now);
                if let Some(sink) = &noise_sink {
                    sink.try_send(JobLogEntry::info(bar));
                }
            }
        }
        if line.is_empty() {
            continue;
        }
        if let Some(tracker) = &tracker {
            tracker.record_line(line);
        }
        let level = dialect.determine_log_level(line);
        if tx.try_send(JobLogEntry::new(level, line)).is_err() {
            dropped_count.fetch_add(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

/// Run a `BaiduPCS-Go` or `aliyunpan` command, capturing stdout and stderr
/// with CR-splitting progress bar tracking and marker preservation.
pub(in crate::processors) async fn run_netdisk_with_logs(
    dialect: NetdiskCliDialect,
    command: &mut Command,
    tracker: Option<Arc<UploadTracker>>,
    log_sink: Option<JobLogSink>,
    stop: &tokio_util::sync::CancellationToken,
) -> srec_core::CoreResult<CommandOutput> {
    run_logged_command_until(
        command,
        CommandMode::Netdisk { dialect, tracker },
        log_sink,
        Some(stop),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn consume_baidupcs_stream_throttles_bar_and_keeps_markers() {
        let input = "[1] 加入上传队列: D:\\rec\\a.flv\n\
                     \r[1] ↑ 1.00MB/9.00MB 1.00MB/s in 3s ............\
                     \r[1] ↑ 2.00MB/9.00MB 1.00MB/s in 6s ............\
                     [1] 上传文件失败, 网络请求错误, 重试 1/3\n\
                     \r[1] ↑ 3.00MB/9.00MB 1.00MB/s in 3s ............\n\
                     [1] 上传文件成功, 保存到网盘路径: /rec/a.flv\n"
            .as_bytes();

        let (log_tx, mut log_rx) = tokio::sync::mpsc::channel::<JobLogEntry>(16);
        let dropped = Arc::new(AtomicUsize::new(0));
        let overlong = Arc::new(AtomicUsize::new(0));

        consume_netdisk_stream(
            NetdiskCliDialect::BaiduPcs,
            input,
            None,
            None,
            log_tx,
            dropped.clone(),
            overlong.clone(),
        )
        .await
        .expect("stream drains");

        let messages: Vec<_> = std::iter::from_fn(|| log_rx.try_recv().ok())
            .map(|entry| entry.message)
            .collect();
        assert_eq!(
            messages,
            vec![
                "[1] 加入上传队列: D:\\rec\\a.flv".to_string(),
                "[1] 上传文件失败, 网络请求错误, 重试 1/3".to_string(),
                "[1] 上传文件成功, 保存到网盘路径: /rec/a.flv".to_string(),
            ]
        );
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn baidupcs_tracker_reports_job_wide_progress_once_a_second() {
        use tokio::io::AsyncWriteExt;

        const MIB: u64 = 1024 * 1024;
        let inputs = ["/rec/a.flv".to_string(), "/rec/b.flv".to_string()];
        let sizes = HashMap::from([
            (inputs[0].clone(), 100 * MIB),
            (inputs[1].clone(), 300 * MIB),
        ]);
        let none: HashMap<String, String> = HashMap::new();
        let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel(8);
        let tracker = Arc::new(UploadTracker::new(
            NetdiskCliDialect::BaiduPcs,
            ProgressReporter::new("job", progress_tx),
            UploadCounts::of_job(ProgressKind::BaiduPcs, &inputs, &sizes, &none, &none, &none),
            &inputs,
            &sizes,
        ));

        let start = tokio::time::Instant::now();
        let script = [
            (
                250,
                "[1] 加入上传队列: /rec/a.flv\n[2] 加入上传队列: /rec/b.flv\n\
                 [1] 准备上传: /rec/a.flv\n[2] 准备上传: /rec/b.flv\n\
                 \r[1] ↑ 10.00MB/100.00MB 5.00MB/s in 2s ............\
                 \r[2] ↑ 30.00MB/300.00MB 10.00MB/s in 3s ............\
                 \r[1] ↑ 20.00MB/100.00MB 5.00MB/s in 4s ............\
                 \r[2] ↑ 60.00MB/300.00MB 10.00MB/s in 6s ............",
            ),
            (
                1250,
                "\r[1] ↑ 100.00MB/100.00MB 5.00MB/s in 20s ............\
                 \r[2] ↑ 120.00MB/300.00MB 12.00MB/s in 8s ............\
                 \n[1] 上传文件成功, 保存到网盘路径: /rec/a.flv\n\
                 \r[2] ↑ 150.00MB/300.00MB 12.00MB/s in 10s ............",
            ),
            (
                2250,
                "\n[2] 秒传成功, 保存到网盘路径: /rec/b.flv\n\
                 \n上传结束, 时间: 3s, 总大小: 400.00MB\n",
            ),
        ];
        let (mut output, reader) = tokio::io::duplex(4096);
        let write = async move {
            for (at_ms, text) in script {
                tokio::time::sleep_until(start + Duration::from_millis(at_ms)).await;
                output.write_all(text.as_bytes()).await.unwrap();
            }
        };
        let (log_tx, _log_rx) = tokio::sync::mpsc::channel(16);
        let read = consume_netdisk_stream(
            NetdiskCliDialect::BaiduPcs,
            reader,
            Some(tracker.clone()),
            None,
            log_tx,
            Arc::default(),
            Arc::default(),
        );
        let (read, ()) = tokio::join!(tracker.report_while(read), write);
        read.unwrap();

        let reports: Vec<_> = std::iter::from_fn(|| progress_rx.try_recv().ok())
            .map(|update| {
                let s = update.snapshot;
                (
                    (s.files_done, s.files_total),
                    (s.bytes_done, s.bytes_total, s.percent),
                    (s.speed_bytes_per_sec, s.eta_secs),
                    s.current_file,
                )
            })
            .collect();
        let mib_per_sec = |speed: f64| Some(speed * MIB as f64);
        assert_eq!(
            reports,
            [
                (
                    (Some(0), Some(2)),
                    (Some(80 * MIB), Some(400 * MIB), Some(20.0)),
                    (mib_per_sec(15.0), Some(320.0 / 15.0)),
                    None,
                ),
                (
                    (Some(1), Some(2)),
                    (Some(250 * MIB), Some(400 * MIB), Some(62.5)),
                    (mib_per_sec(12.0), Some(150.0 / 12.0)),
                    Some("b.flv".to_string()),
                ),
                (
                    (Some(2), Some(2)),
                    (Some(400 * MIB), Some(400 * MIB), Some(100.0)),
                    (None, None),
                    None,
                ),
            ]
        );
    }

    #[test]
    fn netdisk_noise_and_level_classification() {
        assert!(is_netdisk_progress_noise(
            "[1] ↑ 12.00MB/120.00MB 3.50MB/s in 3s ............"
        ));
        assert!(is_netdisk_progress_noise(
            "[1] ↑ 12.00MB/120.00MB(10.00%) 3.50MB/s(7.00MB/s) in 3s, left 30s ............"
        ));
        assert!(!is_netdisk_progress_noise(
            "[1] 上传文件成功, 保存到网盘路径: /rec/a.flv"
        ));
        assert!(!is_netdisk_progress_noise("[1] 加入上传队列: /rec/a.flv"));

        for (line, level) in [
            ("[1] 上传文件失败, 上传文件错误", LogLevel::Error),
            ("[1] 上传文件失败, 上传文件错误, 重试 1/3", LogLevel::Warn),
            ("警告: 遍历错误: xx", LogLevel::Error),
            ("[1] 上传文件成功, 保存到网盘路径: /a", LogLevel::Info),
        ] {
            assert_eq!(
                NetdiskCliDialect::BaiduPcs.determine_log_level(line),
                level,
                "{line}"
            );
        }

        for (line, level) in [
            (
                "[1] 2026-04-01 12:00:00 秒传失败，开始正常上传文件",
                LogLevel::Info,
            ),
            ("[1] 上传文件失败, 重试 1/3", LogLevel::Warn),
            (
                "[1] 2026-04-01 12:00:00 文件上传结果： 失败！",
                LogLevel::Error,
            ),
            (
                "panic: runtime error: invalid memory address or nil pointer dereference",
                LogLevel::Error,
            ),
            (
                "[1] 2026-04-01 12:00:00 上传文件成功, 保存到网盘路径: /a",
                LogLevel::Info,
            ),
        ] {
            assert_eq!(
                NetdiskCliDialect::AliyunPan.determine_log_level(line),
                level,
                "{line}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn aliyunpan_stream_tracks_progress_and_internal_retries() {
        use tokio::io::AsyncWriteExt;

        const MIB: u64 = 1024 * 1024;
        let inputs = [
            "/rec/a.mp4".to_string(),
            "/rec/b.mp4".to_string(),
            "/rec/c.mp4".to_string(),
        ];
        let sizes = HashMap::from([
            (inputs[0].clone(), 100 * MIB),
            (inputs[1].clone(), 50 * MIB),
            (inputs[2].clone(), 200 * MIB),
        ]);
        let none: HashMap<String, String> = HashMap::new();
        let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel(8);
        let tracker = Arc::new(UploadTracker::new(
            NetdiskCliDialect::AliyunPan,
            ProgressReporter::new("job", progress_tx),
            UploadCounts::of_job(
                ProgressKind::AliyunPan,
                &inputs,
                &sizes,
                &none,
                &none,
                &none,
            ),
            &inputs,
            &sizes,
        ));

        let start = tokio::time::Instant::now();
        let script = [
            (
                200,
                "[1] 加入上传队列: /rec/a.mp4\n\
                 [2] 加入上传队列: /rec/b.mp4\n\
                 [3] 加入上传队列: /rec/c.mp4\n\
                 [1] 2026-04-01 12:00:00 准备上传: /rec/a.mp4 => /rec/a.mp4\n\
                 [1] 2026-04-01 12:00:00 秒传失败，开始正常上传文件\n\
                 \r[1] ↑ 25.00MB/100.00MB(25.00%) 5.00MB/s(5.00MB/s) in 5s, left 15s ............\n\
                 [1] 2026-04-01 12:00:06 文件上传结果： 失败！\n\
                 [1] 上传文件失败, 重试 1/3\n\
                 [1] 2026-04-01 12:00:08 准备上传: /rec/a.mp4 => /rec/a.mp4\n\
                 \r[1] ↑ 50.00MB/100.00MB(50.00%) 10.00MB/s(25.00MB/s) in 5s, left 5s ............",
            ),
            (
                1250,
                "\n[1] 2026-04-01 12:00:15 上传文件成功, 保存到网盘路径: /rec/a.mp4\n\
                 [2] 2026-04-01 12:00:15 准备上传: /rec/b.mp4 => /rec/b.mp4\n\
                 [2] 2026-04-01 12:00:15 检测到同名文件，跳过上传\n\
                 [3] 2026-04-01 12:00:16 准备上传: /rec/c.mp4 => /rec/c.mp4\n\
                 [3] 2026-04-01 12:00:16 上传文件的大小超出限制\n\
                 [3] 2026-04-01 12:00:16 文件上传结果： 失败！\n\
                 以下文件上传失败:\n\
                 3  /rec/c.mp4\n\
                 上传结束, 时间: 16s, 总大小: 100.00MB\n",
            ),
        ];
        let (mut output, reader) = tokio::io::duplex(4096);
        let write = async move {
            for (at_ms, text) in script {
                tokio::time::sleep_until(start + Duration::from_millis(at_ms)).await;
                output.write_all(text.as_bytes()).await.unwrap();
            }
        };
        let (log_tx, mut log_rx) = tokio::sync::mpsc::channel(32);
        let read = consume_netdisk_stream(
            NetdiskCliDialect::AliyunPan,
            reader,
            Some(tracker.clone()),
            None,
            log_tx,
            Arc::default(),
            Arc::default(),
        );
        let (read, ()) = tokio::join!(tracker.report_while(read), write);
        read.unwrap();

        let reports: Vec<_> = std::iter::from_fn(|| progress_rx.try_recv().ok())
            .map(|u| u.snapshot)
            .collect();
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0].kind, ProgressKind::AliyunPan);
        assert_eq!(reports[0].bytes_done, Some(50 * MIB));
        assert_eq!(reports[0].speed_bytes_per_sec, Some(10.0 * MIB as f64));
        assert_eq!(reports[0].current_file.as_deref(), Some("a.mp4"));
        assert_eq!(reports[1].files_done, Some(2));
        assert_eq!(reports[1].files_total, Some(2));
        assert_eq!(reports[1].bytes_done, Some(150 * MIB));
        assert_eq!(reports[1].bytes_total, Some(150 * MIB));
        assert_eq!(reports[1].percent, Some(100.0));

        let logs: Vec<_> = std::iter::from_fn(|| log_rx.try_recv().ok()).collect();
        let outcomes = parse_netdisk_upload_outcomes(NetdiskCliDialect::AliyunPan, &logs, &inputs);
        assert!(outcomes.finished);
        assert_eq!(
            outcomes
                .completed
                .get("/rec/a.mp4")
                .and_then(|v| v.as_deref()),
            Some("/rec/a.mp4")
        );
        assert!(outcomes.skipped.contains_key("/rec/b.mp4"));
        assert!(outcomes.permanent.contains_key("/rec/c.mp4"));
        assert!(outcomes.failed.is_empty());
        assert_eq!(detect_aliyunpan_auth_error(&logs), None);
    }

    #[tokio::test]
    async fn consume_netdisk_stream_tracks_outcomes_losslessly_despite_log_drops() {
        let count = 300_usize;
        let inputs: Vec<String> = (1..=count)
            .map(|i| format!("/rec/part_{i:03}.mp4"))
            .collect();
        let sizes: HashMap<String, u64> = inputs.iter().map(|p| (p.clone(), 1024)).collect();
        let (progress_tx, _progress_rx) = tokio::sync::mpsc::channel(4);
        let tracker = Arc::new(UploadTracker::new(
            NetdiskCliDialect::AliyunPan,
            ProgressReporter::new("job-lossless", progress_tx),
            UploadCounts::of_job::<(), ()>(
                ProgressKind::AliyunPan,
                &inputs,
                &sizes,
                &HashMap::new(),
                &HashMap::new(),
                &HashMap::new(),
            ),
            &inputs,
            &sizes,
        ));

        let mut payload = String::new();
        for (idx, path) in inputs.iter().enumerate() {
            let id = idx + 1;
            payload.push_str(&format!("[{id}] 加入上传队列: {path}\n"));
            payload.push_str(&format!(
                "[{id}] 2026-04-01 12:00:00 准备上传: {path} => /rec/part_{id:03}.mp4\n"
            ));
            payload.push_str(&format!("[{id}] 2026-04-01 12:00:00 正在计算文件SHA1...\n"));
            payload.push_str(&format!(
                "[{id}] 2026-04-01 12:00:01 上传文件成功, 保存到网盘路径: /rec/part_{id:03}.mp4\n"
            ));
        }
        payload.push_str("上传结束, 时间: 10s, 总大小: 300KB\n");

        // Deliberately tiny channel with no consumer so almost all UI log lines drop.
        let (log_tx, _log_rx) = tokio::sync::mpsc::channel(1);
        let dropped = Arc::new(AtomicUsize::new(0));
        consume_netdisk_stream(
            NetdiskCliDialect::AliyunPan,
            payload.as_bytes(),
            Some(tracker.clone()),
            None,
            log_tx,
            dropped.clone(),
            Arc::default(),
        )
        .await
        .unwrap();

        assert!(dropped.load(Ordering::Relaxed) > 1000);
        let outcomes = tracker.take_outcomes();
        assert!(outcomes.finished);
        assert_eq!(outcomes.completed.len(), count);
        assert_eq!(outcomes.orphan_successes, 0);
        assert!(outcomes.failed.is_empty());
    }
}
