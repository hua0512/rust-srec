//! Rclone stderr streaming, JSON/legacy stats parsing, and command execution.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::Mutex;
use serde::Deserialize;
use tokio::io::AsyncRead;
use tokio::process::Command;

use super::super::traits::JobLogSink;
use super::super::utils::{
    CappedLines, CommandMode, CommandOutput, RcloneRunState, parse_eta_to_secs,
    parse_size_to_bytes, parse_speed_to_bytes_per_sec, run_logged_command,
};
use srec_core::domain::processor::{
    JobLogEntry, JobPhase, JobProgressSnapshot, LogLevel, ProgressKind, ProgressReporter,
    progress_file_name,
};

fn parse_rclone_stats_line(line: &str) -> Option<JobProgressSnapshot> {
    let idx = line.find("Transferred:")?;
    let rest = line[idx + "Transferred:".len()..].trim();
    let parts: Vec<&str> = rest.split(',').map(|p| p.trim()).collect();
    if parts.is_empty() {
        return None;
    }

    let (done_str, total_str) = parts[0].split_once('/')?;
    let bytes_done = parse_size_to_bytes(done_str)?;
    let bytes_total = parse_size_to_bytes(total_str)?;

    let percent = parts
        .get(1)
        .and_then(|p| p.strip_suffix('%'))
        .and_then(|p| p.trim().parse::<f32>().ok());

    let speed_bytes_per_sec = parts.get(2).and_then(|p| parse_speed_to_bytes_per_sec(p));

    let eta_secs = parts.get(3).and_then(|p| {
        let p = p.strip_prefix("ETA").unwrap_or(p).trim();
        parse_eta_to_secs(p)
    });

    let mut snapshot = JobProgressSnapshot::new(ProgressKind::Rclone);
    snapshot.bytes_done = Some(bytes_done);
    snapshot.bytes_total = Some(bytes_total);
    snapshot.percent = percent;
    snapshot.speed_bytes_per_sec = speed_bytes_per_sec;
    snapshot.eta_secs = eta_secs;
    // Parsed fields only — never the source line. Every report is kept in
    // progress_cache and copied on each progress read and WebSocket broadcast,
    // so raw must stay small and fixed-shape.
    snapshot.raw = serde_json::json!({
        "bytes_done": bytes_done,
        "bytes_total": bytes_total,
        "percent": percent,
        "speed_bytes_per_sec": speed_bytes_per_sec,
        "eta_secs": eta_secs,
    });
    Some(snapshot)
}

#[derive(Deserialize)]
struct RcloneJsonLine {
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    msg: Option<String>,
    #[serde(default)]
    stats: Option<RcloneJsonStats>,
}

#[derive(Deserialize)]
struct RcloneJsonStats {
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default, rename = "totalBytes")]
    total_bytes: Option<u64>,
    #[serde(default)]
    speed: Option<f64>,
    #[serde(default)]
    eta: Option<f64>,
    #[serde(default)]
    transfers: Option<u64>,
    #[serde(default, rename = "totalTransfers")]
    total_transfers: Option<u64>,
    #[serde(default)]
    transferring: Vec<RcloneTransfer>,
    #[serde(default)]
    errors: Option<u64>,
    #[serde(default, rename = "lastError")]
    last_error: Option<String>,
    #[serde(default, rename = "fatalError")]
    fatal_error: Option<bool>,
}

#[derive(Deserialize)]
struct RcloneTransfer {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    bytes: Option<u64>,
}

fn map_rclone_json_level(level: Option<&str>) -> LogLevel {
    let Some(level) = level else {
        return LogLevel::Info;
    };
    if level.eq_ignore_ascii_case("error")
        || level.eq_ignore_ascii_case("critical")
        || level.eq_ignore_ascii_case("alert")
        || level.eq_ignore_ascii_case("emergency")
    {
        LogLevel::Error
    } else if level.eq_ignore_ascii_case("warning") {
        LogLevel::Warn
    } else if level.eq_ignore_ascii_case("debug") {
        LogLevel::Debug
    } else {
        LogLevel::Info
    }
}

fn snapshot_from_json_stats(stats: RcloneJsonStats) -> JobProgressSnapshot {
    let mut snapshot = JobProgressSnapshot::new(ProgressKind::Rclone);
    snapshot.bytes_done = stats.bytes;
    snapshot.bytes_total = stats.total_bytes.filter(|total| *total > 0);
    snapshot.percent = match (snapshot.bytes_done, snapshot.bytes_total) {
        (Some(done), Some(total)) => {
            Some((done as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32)
        }
        _ => None,
    };
    snapshot.speed_bytes_per_sec = stats.speed;
    snapshot.eta_secs = stats.eta;
    snapshot.files_done = stats.transfers;
    snapshot.files_total = stats.total_transfers.filter(|total| *total > 0);
    snapshot.current_file = match stats.transferring.as_slice() {
        [transfer] => transfer.name.as_deref().and_then(progress_file_name),
        _ => None,
    };
    snapshot.phase = if stats.transferring.is_empty() {
        (stats.bytes.unwrap_or(0) == 0 && stats.transfers.unwrap_or(0) == 0)
            .then_some(JobPhase::Preparing)
    } else if stats
        .transferring
        .iter()
        .all(|transfer| transfer.bytes.unwrap_or(0) == 0)
    {
        Some(JobPhase::Preparing)
    } else {
        (snapshot.bytes_total.is_some() && snapshot.bytes_done == snapshot.bytes_total)
            .then_some(JobPhase::Finalizing)
    };
    snapshot.raw = serde_json::json!({
        "transfers": stats.transfers,
        "totalTransfers": stats.total_transfers,
    });
    snapshot
}

struct RcloneProgressDiagnostics {
    errors: u64,
    last_error: Option<String>,
    fatal_error: bool,
}

#[allow(clippy::large_enum_variant)]
enum ParsedRcloneLine {
    Progress {
        snapshot: JobProgressSnapshot,
        diagnostics: Option<RcloneProgressDiagnostics>,
    },
    Log(JobLogEntry),
}

fn parse_rclone_line(line: &str) -> ParsedRcloneLine {
    let trimmed = line.trim();
    if trimmed.starts_with('{')
        && let Ok(parsed) = serde_json::from_str::<RcloneJsonLine>(trimmed)
    {
        if let Some(mut stats) = parsed.stats {
            let last_error = stats.last_error.take().and_then(|msg| {
                let trimmed = msg.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.len() == msg.len() {
                    Some(msg)
                } else {
                    Some(trimmed.to_owned())
                }
            });
            let diagnostics = RcloneProgressDiagnostics {
                errors: stats.errors.unwrap_or(0),
                last_error,
                fatal_error: stats.fatal_error.unwrap_or(false),
            };
            return ParsedRcloneLine::Progress {
                snapshot: snapshot_from_json_stats(stats),
                diagnostics: Some(diagnostics),
            };
        }
        let level = map_rclone_json_level(parsed.level.as_deref());
        let message = match parsed.msg.map(|msg| msg.trim().to_string()) {
            Some(msg) if !msg.is_empty() => msg,
            _ => trimmed.to_string(),
        };
        return ParsedRcloneLine::Log(JobLogEntry::new(level, message));
    }

    if let Some(snapshot) = parse_rclone_stats_line(line) {
        return ParsedRcloneLine::Progress {
            snapshot,
            diagnostics: None,
        };
    }
    ParsedRcloneLine::Log(JobLogEntry::new(determine_rclone_log_level(line), line))
}

fn determine_rclone_log_level(line: &str) -> LogLevel {
    if line.contains("ERROR") || line.contains("Failed") || line.contains("error:") {
        LogLevel::Error
    } else if line.contains("NOTICE") || line.contains("WARNING") || line.contains("WARN") {
        LogLevel::Warn
    } else {
        LogLevel::Info
    }
}

pub(in crate::processors) async fn consume_rclone_stderr<R: AsyncRead + Unpin>(
    reader: R,
    progress: ProgressReporter,
    state: Arc<Mutex<RcloneRunState>>,
    tx: tokio::sync::mpsc::Sender<JobLogEntry>,
    dropped_count: Arc<AtomicUsize>,
    overlong_count: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let mut lines = CappedLines::new(reader, overlong_count);
    let mut last_error_count = 0u64;
    let mut last_error_message: Option<String> = None;
    let mut saw_fatal_error = false;
    while let Some(line) = lines.next_line().await? {
        match parse_rclone_line(&line) {
            ParsedRcloneLine::Progress {
                snapshot,
                diagnostics,
            } => {
                progress.report(snapshot);
                if let Some(diag) = diagnostics {
                    if diag.errors < last_error_count {
                        last_error_count = 0;
                        last_error_message = None;
                    }
                    let fatal_flipped = diag.fatal_error && !saw_fatal_error;
                    let count_increased = diag.errors > last_error_count;
                    let message_changed =
                        diag.last_error.is_some() && diag.last_error != last_error_message;
                    if fatal_flipped || message_changed {
                        let mut run_state = state.lock();
                        if fatal_flipped {
                            saw_fatal_error = true;
                            run_state.fatal_error = true;
                        }
                        if message_changed && let Some(msg) = &diag.last_error {
                            run_state.last_stats_error = Some(msg.clone());
                        }
                    }
                    if count_increased || message_changed {
                        last_error_count = diag.errors;
                        let message = if let Some(msg) = diag.last_error {
                            let formatted = if last_error_count > 0 {
                                format!("rclone transfer error (#{last_error_count}): {msg}")
                            } else {
                                format!("rclone transfer error: {msg}")
                            };
                            last_error_message = Some(msg);
                            formatted
                        } else {
                            format!("rclone reported {last_error_count} transfer error(s)")
                        };
                        if tx.try_send(JobLogEntry::warn(message)).is_err() {
                            dropped_count.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            ParsedRcloneLine::Log(entry) => {
                if tx.try_send(entry).is_err() {
                    dropped_count.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
    Ok(())
}

pub(in crate::processors) async fn run_rclone_with_progress(
    command: &mut Command,
    progress: &ProgressReporter,
    log_sink: Option<JobLogSink>,
) -> srec_core::CoreResult<CommandOutput> {
    run_logged_command(
        command,
        CommandMode::Rclone {
            progress: progress.clone(),
            state: Arc::default(),
        },
        log_sink,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::super::super::utils::MAX_LINE_BYTES;
    use super::*;

    const RCLONE_JSON_STATS_LINE: &str = r#"{"time":"2026-07-26T14:06:28.7986513+02:00","level":"notice","msg":"50.059 MiB / 100 MiB, 50%, 25.090 MiB/s, ETA 1s","stats":{"bytes":229376,"checks":0,"deletedDirs":0,"deletes":0,"elapsedTime":1.999943,"errors":0,"eta":2,"fatalError":false,"listed":1,"renames":0,"retryError":false,"speed":131072,"totalBytes":508811,"totalChecks":0,"totalTransfers":1,"transferTime":1.999943,"transferring":[{"bytes":229376,"eta":2,"group":"global_stats","name":"clip.mp4","percentage":45,"size":508811,"speed":114720.5,"speedAvg":131072}],"transfers":0},"source":"slog/logger.go:256"}"#;

    #[test]
    fn parse_rclone_line_json_stats_becomes_progress() {
        let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(RCLONE_JSON_STATS_LINE)
        else {
            panic!("stats JSON line should parse as progress");
        };

        assert_eq!(snapshot.kind, ProgressKind::Rclone);
        assert_eq!(snapshot.bytes_done, Some(229376));
        assert_eq!(snapshot.bytes_total, Some(508811));
        let percent = snapshot.percent.expect("percent computed from totals");
        assert!((percent - 45.08).abs() < 0.05, "got {percent}");
        assert_eq!(snapshot.speed_bytes_per_sec, Some(131072.0));
        assert_eq!(snapshot.eta_secs, Some(2.0));
        assert_eq!(
            (
                snapshot.files_done,
                snapshot.files_total,
                snapshot.current_file.as_deref()
            ),
            (Some(0), Some(1), Some("clip.mp4"))
        );
        assert_eq!(
            snapshot.raw,
            serde_json::json!({"transfers": 0, "totalTransfers": 1})
        );
    }

    #[test]
    fn parse_rclone_line_names_the_file_in_flight_without_its_directories() {
        let line = r#"{"level":"notice","stats":{"bytes":10,"totalBytes":40,"transferring":[{"name":"day/sub/clip2.mp4","bytes":10}],"transfers":1,"totalTransfers":2}}"#;
        let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(line) else {
            panic!("stats JSON line should parse as progress");
        };
        assert_eq!(snapshot.current_file.as_deref(), Some("clip2.mp4"));

        let line = r#"{"level":"notice","stats":{"bytes":10,"totalBytes":40,"transferring":[{"name":"clip2.mp4","bytes":6},{"name":"clip3.mp4","bytes":4}],"transfers":0,"totalTransfers":2}}"#;
        let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(line) else {
            panic!("stats JSON line with two transfers in flight should parse as progress");
        };
        assert_eq!(snapshot.current_file, None);

        let line = r#"{"level":"notice","stats":{"bytes":40,"totalBytes":40,"speed":20,"eta":0,"transfers":2,"totalTransfers":2}}"#;
        let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(line) else {
            panic!("stats JSON line without transfers in flight should parse as progress");
        };
        assert_eq!(
            (snapshot.percent, snapshot.current_file),
            (Some(100.0), None)
        );
    }

    #[test]
    fn parse_rclone_line_json_stats_with_unknown_totals() {
        let line = r#"{"level":"notice","msg":"early tick","stats":{"bytes":0,"totalBytes":0,"speed":0,"eta":null,"transfers":0,"totalTransfers":0}}"#;
        let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(line) else {
            panic!("stats JSON line should parse as progress");
        };

        assert_eq!(snapshot.bytes_done, Some(0));
        assert_eq!(snapshot.bytes_total, None, "totalBytes=0 means unknown");
        assert_eq!(snapshot.percent, None);
        assert_eq!(snapshot.eta_secs, None);
        assert_eq!(snapshot.files_total, None, "totalTransfers=0 means unknown");
    }

    #[test]
    fn parse_rclone_line_json_stats_phases() {
        let phase = |stats: &str| {
            let line = format!(r#"{{"level":"notice","stats":{stats}}}"#);
            let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(&line) else {
                panic!("stats JSON line should parse as progress");
            };
            snapshot.phase
        };
        for stats in [
            r#"{"bytes":0,"totalBytes":0,"checks":0,"totalChecks":0,"transfers":0,"totalTransfers":0}"#,
            r#"{"bytes":0,"totalBytes":0,"checks":0,"totalChecks":1,"checking":["rec.flv"],"transfers":0,"totalTransfers":0}"#,
            r#"{"bytes":0,"totalBytes":67108864,"transfers":0,"totalTransfers":1,"transferring":[{"name":"rec.flv","bytes":0}]}"#,
            r#"{"bytes":40,"totalBytes":80,"transfers":1,"totalTransfers":2,"transferring":[{"name":"b.flv","bytes":0}]}"#,
        ] {
            assert_eq!(phase(stats), Some(JobPhase::Preparing), "{stats}");
        }
        for stats in [
            r#"{"bytes":1077248,"totalBytes":67108864,"transfers":0,"totalTransfers":1,"transferring":[{"name":"rec.flv","bytes":1077248}]}"#,
            r#"{"bytes":10,"totalBytes":80,"transfers":0,"totalTransfers":2,"transferring":[{"name":"a.flv","bytes":10},{"name":"b.flv","bytes":0}]}"#,
            r#"{"bytes":40,"totalBytes":40,"checks":0,"totalChecks":1,"checking":["b.flv"],"transfers":1,"totalTransfers":1}"#,
        ] {
            assert_eq!(phase(stats), None, "{stats}");
        }
        assert_eq!(
            phase(
                r#"{"bytes":67108864,"totalBytes":67108864,"transfers":0,"totalTransfers":1,"transferring":[{"name":"rec.flv","bytes":67108864}]}"#
            ),
            Some(JobPhase::Finalizing)
        );
    }

    #[test]
    fn parse_rclone_line_json_log_maps_levels() {
        for (json_level, expected) in [
            ("error", LogLevel::Error),
            ("critical", LogLevel::Error),
            ("warning", LogLevel::Warn),
            ("notice", LogLevel::Info),
            ("info", LogLevel::Info),
            ("debug", LogLevel::Debug),
            ("something-new", LogLevel::Info),
        ] {
            let line = format!(r#"{{"level":"{json_level}","msg":"the message"}}"#);
            let ParsedRcloneLine::Log(entry) = parse_rclone_line(&line) else {
                panic!("JSON line without stats should parse as log");
            };
            assert_eq!(entry.level, expected, "level {json_level}");
            assert_eq!(entry.message, "the message");
        }
    }

    #[test]
    fn parse_rclone_line_legacy_transferred_text() {
        let line = "Transferred:   1.500 MiB / 3 MiB, 50%, 512 KiB/s, ETA 3s";
        let ParsedRcloneLine::Progress { snapshot, .. } = parse_rclone_line(line) else {
            panic!("Transferred: text should parse as progress");
        };

        assert_eq!(snapshot.bytes_done, Some(1_572_864));
        assert_eq!(snapshot.bytes_total, Some(3_145_728));
        assert_eq!(snapshot.percent, Some(50.0));
        assert_eq!(snapshot.speed_bytes_per_sec, Some(524_288.0));
        assert_eq!(snapshot.eta_secs, Some(3.0));
        assert!(
            snapshot.raw.get("line").is_none(),
            "raw must not embed the source line"
        );
    }

    #[test]
    fn parse_rclone_line_plain_text_is_log() {
        for (line, level) in [
            (
                "2026/07/26 12:00:00 ERROR : clip.mp4: Failed to copy",
                LogLevel::Error,
            ),
            ("just some output", LogLevel::Info),
        ] {
            let ParsedRcloneLine::Log(entry) = parse_rclone_line(line) else {
                panic!("plain text should parse as log: {line}");
            };
            assert_eq!(entry.level, level, "{line}");
        }
    }

    #[tokio::test]
    async fn consume_rclone_stderr_skips_overlong_lines_and_resumes() {
        let mut input = vec![b'x'; MAX_LINE_BYTES + 1024];
        input.push(b'\n');
        input.extend_from_slice(RCLONE_JSON_STATS_LINE.as_bytes());
        input.push(b'\n');
        input.extend_from_slice(b"plain log line\n");

        let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel(8);
        let progress = ProgressReporter::new("job-1", progress_tx);
        let state = Arc::new(Mutex::new(RcloneRunState::default()));
        let (log_tx, mut log_rx) = tokio::sync::mpsc::channel::<JobLogEntry>(8);
        let dropped = Arc::new(AtomicUsize::new(0));
        let overlong = Arc::new(AtomicUsize::new(0));

        consume_rclone_stderr(
            input.as_slice(),
            progress,
            state.clone(),
            log_tx,
            dropped.clone(),
            overlong.clone(),
        )
        .await
        .expect("reader completes after skipping the overlong line");

        let update = progress_rx.try_recv().expect("one progress snapshot");
        assert_eq!(update.snapshot.bytes_done, Some(229376));
        assert!(progress_rx.try_recv().is_err());

        let entry = log_rx.try_recv().expect("one log entry");
        assert_eq!(entry.message, "plain log line");
        assert!(log_rx.try_recv().is_err());

        assert_eq!(overlong.load(Ordering::Relaxed), 1);
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn consume_rclone_stderr_surfaces_stats_error_transitions_and_fatal_flag() {
        let stream = concat!(
            r#"{"level":"notice","stats":{"bytes":100,"totalBytes":1000,"errors":0,"fatalError":false}}"#,
            "\n",
            r#"{"level":"notice","stats":{"bytes":100,"totalBytes":1000,"errors":1,"lastError":"googleapi: Error 403: rateLimitExceeded","fatalError":false}}"#,
            "\n",
            r#"{"level":"notice","stats":{"bytes":100,"totalBytes":1000,"errors":1,"lastError":"googleapi: Error 403: rateLimitExceeded","fatalError":false}}"#,
            "\n",
            r#"{"level":"notice","stats":{"bytes":100,"totalBytes":1000,"errors":2,"lastError":"googleapi: Error 403: rateLimitExceeded","fatalError":false}}"#,
            "\n",
            r#"{"level":"notice","stats":{"bytes":100,"totalBytes":1000,"errors":1,"lastError":"googleapi: Error 403: rateLimitExceeded","fatalError":false}}"#,
            "\n",
            r#"{"level":"notice","stats":{"bytes":0,"totalBytes":1000,"errors":0,"fatalError":false}}"#,
            "\n",
            r#"{"level":"notice","stats":{"bytes":100,"totalBytes":1000,"errors":1,"lastError":"googleapi: Error 403: userRateLimitExceeded","fatalError":true}}"#,
            "\n",
        );

        let (progress_tx, _progress_rx) = tokio::sync::mpsc::channel(8);
        let progress = ProgressReporter::new("job-2", progress_tx);
        let state = Arc::new(Mutex::new(RcloneRunState::default()));
        let (log_tx, mut log_rx) = tokio::sync::mpsc::channel::<JobLogEntry>(8);

        consume_rclone_stderr(
            stream.as_bytes(),
            progress,
            state.clone(),
            log_tx,
            Arc::default(),
            Arc::default(),
        )
        .await
        .expect("stream drains");

        let logs: Vec<_> = std::iter::from_fn(|| log_rx.try_recv().ok())
            .map(|entry| (entry.level, entry.message))
            .collect();

        assert_eq!(
            logs,
            vec![
                (
                    LogLevel::Warn,
                    "rclone transfer error (#1): googleapi: Error 403: rateLimitExceeded"
                        .to_string(),
                ),
                (
                    LogLevel::Warn,
                    "rclone transfer error (#2): googleapi: Error 403: rateLimitExceeded"
                        .to_string(),
                ),
                (
                    LogLevel::Warn,
                    "rclone transfer error (#1): googleapi: Error 403: rateLimitExceeded"
                        .to_string(),
                ),
                (
                    LogLevel::Warn,
                    "rclone transfer error (#1): googleapi: Error 403: userRateLimitExceeded"
                        .to_string(),
                ),
            ]
        );
        let run_state = state.lock();
        assert!(run_state.fatal_error);
        assert_eq!(
            run_state.last_stats_error.as_deref(),
            Some("googleapi: Error 403: userRateLimitExceeded")
        );
    }
}
