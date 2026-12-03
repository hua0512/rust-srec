//! Atomic/direct file output and zero-buffer-churn streaming writers for ASS, XML, and JSON formats.

pub(crate) mod ass;
pub(crate) mod json;
pub(crate) mod xml;

use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::Path;

use tempfile::NamedTempFile;

use crate::config::{Config, WriteOptions};
use crate::error::{Error, Result};
use crate::layout;
use crate::model::{AssPlan, ConvertReport, ConvertStats, OutputFormat, Pool, RecordPayload};

/// Resolve the target [`OutputFormat`] from `options.format` or `output_path`'s extension.
pub(crate) fn resolve_output_format(
    output_path: &Path,
    explicit: Option<OutputFormat>,
) -> Result<OutputFormat> {
    explicit
        .or_else(|| OutputFormat::from_path(output_path))
        .ok_or_else(|| {
            Error::UnsupportedFormat(format!(
                "cannot infer output format for '{}'",
                output_path.display()
            ))
        })
}

/// Write a pre-computed [`AssPlan`] directly to `writer` without extra heap-allocated buffering.
pub(crate) fn write_ass_writer(
    plan: &AssPlan<'_>,
    mut writer: impl Write,
    config: &Config,
) -> Result<ConvertReport> {
    ass::write_ass(plan.arena, &plan.inner, config, &mut writer)?;
    writer.flush()?;
    Ok(ConvertReport {
        stats: plan.inner.stats,
        warnings: plan.warnings.to_vec(),
    })
}

/// Write a pre-computed [`AssPlan`] to `output_path` honoring `options` (`overwrite` and `atomic`).
pub(crate) fn write_ass_file(
    plan: &AssPlan<'_>,
    output_path: &Path,
    options: WriteOptions,
    config: &Config,
) -> Result<ConvertReport> {
    if let Some(fmt) = options.format
        && fmt != OutputFormat::Ass
    {
        return Err(Error::InvalidConfig(format!(
            "write_ass_file requires OutputFormat::Ass, got {fmt}"
        )));
    }
    write_file_buffered(output_path, options, |out| {
        ass::write_ass(plan.arena, &plan.inner, config, out)?;
        Ok(ConvertReport {
            stats: plan.inner.stats,
            warnings: plan.warnings.to_vec(),
        })
    })
}

/// Write a prepared [`Pool`] directly to `writer` without allocating a redundant 64 KiB `BufWriter`.
pub(crate) fn write_pool_writer(
    pool: &mut Pool,
    format: OutputFormat,
    mut writer: impl Write,
    config: &Config,
) -> Result<ConvertReport> {
    let stats = write_pool_unflushed(pool, format, &mut writer, config)?;
    writer.flush()?;
    Ok(ConvertReport {
        stats,
        warnings: pool.warnings.clone(),
    })
}

/// Write a prepared [`Pool`] to `output_path` honoring `options` (`format`, `overwrite`, `atomic`).
pub(crate) fn write_pool_file(
    pool: &mut Pool,
    output_path: &Path,
    options: WriteOptions,
    config: &Config,
) -> Result<ConvertReport> {
    let format = resolve_output_format(output_path, options.format)?;
    // Check `!overwrite` BEFORE running ASS layout or allocating temporary files.
    if !options.overwrite && output_path.symlink_metadata().is_ok() {
        return Err(Error::OutputExists(output_path.to_path_buf()));
    }
    write_file_buffered(output_path, options, |out| {
        let stats = write_pool_unflushed(pool, format, out, config)?;
        Ok(ConvertReport {
            stats,
            warnings: pool.warnings.clone(),
        })
    })
}

fn write_pool_unflushed(
    pool: &mut Pool,
    format: OutputFormat,
    out: &mut impl Write,
    config: &Config,
) -> Result<ConvertStats> {
    match format {
        OutputFormat::Ass => {
            let plan = layout::layout_pool(pool, config);
            ass::write_ass(&pool.arena, &plan, config, out)?;
            Ok(plan.stats)
        }
        OutputFormat::Xml => {
            let emitted = xml::write_xml(pool, config, out)?;
            Ok(summarize_non_ass(pool, emitted, OutputFormat::Xml, config))
        }
        OutputFormat::Json => {
            let emitted = json::write_json(pool, config, out)?;
            Ok(summarize_non_ass(pool, emitted, OutputFormat::Json, config))
        }
    }
}

fn write_file_buffered<F>(
    output_path: &Path,
    options: WriteOptions,
    write_fn: F,
) -> Result<ConvertReport>
where
    F: FnOnce(&mut BufWriter<&mut std::fs::File>) -> Result<ConvertReport>,
{
    if !options.overwrite && output_path.symlink_metadata().is_ok() {
        return Err(Error::OutputExists(output_path.to_path_buf()));
    }

    let parent = match output_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !parent.exists() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::io_path("creating output directory", parent, e))?;
    }

    if options.atomic {
        let stage_dir = parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf());
        let publish_path = output_path.file_name().map(|name| stage_dir.join(name));
        let publish_target = publish_path.as_deref().unwrap_or(output_path);

        let mut temp = NamedTempFile::new_in(&stage_dir)
            .map_err(|e| Error::io_path("creating staged output", parent, e))?;

        let report = {
            let mut buffered = BufWriter::with_capacity(64 * 1024, temp.as_file_mut());
            let rep = write_fn(&mut buffered).map_err(|err| match err {
                Error::Io(source) => Error::io_path("writing staged output", output_path, source),
                other => other,
            })?;
            buffered
                .flush()
                .map_err(|e| Error::io_path("flushing staged output", output_path, e))?;
            rep
        };

        temp.as_file()
            .sync_all()
            .map_err(|e| Error::io_path("syncing staged output", output_path, e))?;

        if options.overwrite {
            temp.persist(publish_target)
                .map_err(|e| Error::io_path("publishing output", output_path, e.error))?;
        } else {
            temp.persist_noclobber(publish_target).map_err(|e| {
                if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                    Error::OutputExists(output_path.to_path_buf())
                } else {
                    Error::io_path("publishing output", output_path, e.error)
                }
            })?;
        }

        Ok(report)
    } else {
        let mut open_opts = OpenOptions::new();
        open_opts.write(true);
        if options.overwrite {
            open_opts.create(true).truncate(true);
        } else {
            open_opts.create_new(true);
        }
        let mut file = open_opts.open(output_path).map_err(|e| {
            if !options.overwrite && e.kind() == std::io::ErrorKind::AlreadyExists {
                Error::OutputExists(output_path.to_path_buf())
            } else {
                Error::io_path("opening output", output_path, e)
            }
        })?;

        let mut buffered = BufWriter::with_capacity(64 * 1024, &mut file);
        let report = write_fn(&mut buffered).map_err(|err| match err {
            Error::Io(source) => Error::io_path("writing output", output_path, source),
            other => other,
        })?;
        buffered
            .flush()
            .map_err(|e| Error::io_path("flushing output", output_path, e))?;
        Ok(report)
    }
}

fn summarize_non_ass(
    pool: &Pool,
    emitted: usize,
    format: OutputFormat,
    config: &Config,
) -> ConvertStats {
    let mut active_danmaku = 0usize;
    let mut blocked_danmaku = 0usize;
    let mut msgbox_rendered = 0usize;
    let mut msgbox_filtered = 0usize;
    for item in &pool.items {
        match item.payload {
            RecordPayload::Normal(_) | RecordPayload::Special(_) => {
                if item.is_blocked() {
                    blocked_danmaku += 1;
                } else {
                    active_danmaku += 1;
                }
            }
            RecordPayload::SuperChat(_) | RecordPayload::Gift(_) | RecordPayload::Guard(_) => {
                if format == OutputFormat::Json
                    || (item.is_blocked() && !config.output.save_blocked)
                {
                    msgbox_filtered += 1;
                } else {
                    msgbox_rendered += 1;
                }
            }
            RecordPayload::Code | RecordPayload::Unknown(_) => {}
        }
    }
    ConvertStats {
        total_parsed: pool.parsed_count,
        skipped_records: pool.skipped_records,
        active_danmaku,
        blocked_danmaku,
        msgbox_rendered,
        msgbox_filtered,
        emitted_records: emitted,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::io;
    use std::sync::{Arc, Barrier};
    use std::thread;

    use tempfile::TempDir;

    use super::*;
    use crate::model::{
        BASELINE_FONT_SIZE, BlockReasons, DanmakuRecord, NormalMode, TextSpan, WHITE_RGB,
    };

    struct FailingSink;

    impl Write for FailingSink {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "simulated write failure",
            ))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "simulated flush failure",
            ))
        }
    }

    fn sample_pool(text: &str) -> Pool {
        let mut pool = Pool::default();
        let span = pool.arena.intern(text).unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 1_000,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: span,
            payload: RecordPayload::Normal(NormalMode::R2L),
        })
        .unwrap();
        pool
    }

    #[test]
    fn write_output_handles_failing_sink_noclobber_race_direct_non_atomic_and_long_paths() {
        // (a) Failing Write sink in `write_pool_writer` returns `Err(Error::Io(_))`.
        for fmt in [OutputFormat::Ass, OutputFormat::Xml, OutputFormat::Json] {
            let mut pool = sample_pool("io failure check");
            let err =
                write_pool_writer(&mut pool, fmt, FailingSink, &Config::default()).unwrap_err();
            assert!(
                matches!(err, Error::Io(_)),
                "expected Io error for {fmt:?}, got {err:?}"
            );
        }

        // (b) 8-thread barrier-synchronized `write_pool_file` race with `overwrite = false`.
        let race_dir = TempDir::new().unwrap();
        let race_target = race_dir.path().join("concurrent.ass");
        let barrier = Arc::new(Barrier::new(8));

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let target = race_target.clone();
                thread::spawn(move || {
                    let mut pool = sample_pool("race danmaku");
                    let opts = WriteOptions::new()
                        .format(OutputFormat::Ass)
                        .overwrite(false);
                    barrier.wait();
                    write_pool_file(&mut pool, &target, opts, &Config::default())
                })
            })
            .collect();

        let mut ok_count = 0usize;
        let mut exists_count = 0usize;
        for handle in handles {
            match handle.join().unwrap() {
                Ok(report) => {
                    assert_eq!(report.stats.emitted_records, 1);
                    ok_count += 1;
                }
                Err(Error::OutputExists(p)) => {
                    assert_eq!(p, race_target);
                    exists_count += 1;
                }
                Err(other) => panic!("unexpected race error: {other:?}"),
            }
        }
        assert_eq!(ok_count, 1);
        assert_eq!(exists_count, 7);

        let race_contents = std::fs::read_to_string(&race_target).unwrap();
        assert!(race_contents.starts_with("[Script Info]\n"));
        assert!(race_contents.contains("[Events]\n"));
        assert!(race_contents.contains("race\\hdanmaku\n"));

        let remaining: Vec<OsString> = std::fs::read_dir(race_dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(remaining, vec![OsString::from("concurrent.ass")]);

        // (c) Direct non-atomic mode (`atomic = false`) respects `overwrite` and writes cleanly.
        let direct_target = race_dir.path().join("direct.ass");
        let mut direct_pool = sample_pool("direct write");
        let direct_rep = write_pool_file(
            &mut direct_pool,
            &direct_target,
            WriteOptions::new().overwrite(false).atomic(false),
            &Config::default(),
        )
        .unwrap();
        assert_eq!(direct_rep.stats.emitted_records, 1);
        assert!(matches!(
            write_pool_file(
                &mut direct_pool,
                &direct_target,
                WriteOptions::new().overwrite(false).atomic(false),
                &Config::default(),
            ),
            Err(Error::OutputExists(_))
        ));
        write_pool_file(
            &mut direct_pool,
            &direct_target,
            WriteOptions::new().overwrite(true).atomic(false),
            &Config::default(),
        )
        .unwrap();

        // (d) Nested directory path > 270 chars (with CJK & spaces) succeeds via `persist_noclobber`.
        let long_base = TempDir::new().unwrap();
        let mut nested = long_base.path().to_path_buf();
        for idx in 0..7 {
            nested.push(format!("弹幕 归档 folder_segment_{idx:02}_abcdefghij"));
        }
        let long_output = nested.join("直播 字幕长路径 output.ass");
        assert!(long_output.to_string_lossy().chars().count() > 270);

        let no_overwrite = WriteOptions::new()
            .format(OutputFormat::Ass)
            .overwrite(false);
        let mut pool = sample_pool("long path danmaku");
        let report =
            write_pool_file(&mut pool, &long_output, no_overwrite, &Config::default()).unwrap();
        assert_eq!(report.stats.emitted_records, 1);

        let written = std::fs::read_to_string(&long_output).unwrap();
        assert!(written.contains("long\\hpath\\hdanmaku\n"));

        let dup_err =
            write_pool_file(&mut pool, &long_output, no_overwrite, &Config::default()).unwrap_err();
        match dup_err {
            Error::OutputExists(path) => assert_eq!(path, long_output),
            other => panic!("expected OutputExists with original path, got {other:?}"),
        }
    }
}
