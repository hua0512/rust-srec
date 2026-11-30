use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;

use super::super::test_utils::{test_exit_status, utc_datetime};
use super::super::traits::{ConfirmedUpload, UploadAccount, UploadItemStatus};
use super::*;
use srec_core::domain::processor::JobLogEntry;

struct MockAttempt {
    exit_ok: bool,
    lines: Vec<String>,
}

struct MockAliyunPanCommandRunner {
    attempts: Mutex<VecDeque<MockAttempt>>,
    commands: Mutex<Vec<Vec<String>>>,
    envs: Mutex<Vec<Vec<(String, String)>>>,
    sessions: Mutex<VecDeque<Result<AliyunActiveSession>>>,
    default_session: Mutex<AliyunActiveSession>,
}

impl MockAliyunPanCommandRunner {
    fn new(attempts: Vec<MockAttempt>) -> Self {
        Self {
            attempts: Mutex::new(attempts.into()),
            commands: Mutex::new(Vec::new()),
            envs: Mutex::new(Vec::new()),
            sessions: Mutex::new(VecDeque::new()),
            default_session: Mutex::new(AliyunActiveSession {
                user_id: "uid-1".to_string(),
                effective_drive_id: "drive-backup".to_string(),
                pass_drive_id_flag: false,
            }),
        }
    }

    fn with_session(self, session: AliyunActiveSession) -> Self {
        *self.default_session.lock().unwrap() = session;
        self
    }

    fn with_session_sequence(self, sessions: Vec<Result<AliyunActiveSession>>) -> Self {
        *self.sessions.lock().unwrap() = sessions.into();
        self
    }

    fn commands(&self) -> Vec<Vec<String>> {
        self.commands.lock().unwrap().clone()
    }

    fn envs(&self) -> Vec<Vec<(String, String)>> {
        self.envs.lock().unwrap().clone()
    }

    fn processor(runner: Arc<Self>) -> AliyunPanProcessor {
        AliyunPanProcessor::with_command_runner("aliyunpan", runner)
    }
}

#[async_trait]
impl AliyunPanCommandRunner for MockAliyunPanCommandRunner {
    async fn run(
        &self,
        command: Command,
        context: &ProcessorContext,
        tracker: Option<Arc<UploadTracker>>,
        _cli_lease: &CliLease,
    ) -> Result<CommandOutput> {
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let envs: Vec<(String, String)> = command
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|v| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.to_string_lossy().into_owned(),
                    )
                })
            })
            .collect();
        self.commands.lock().unwrap().push(args);
        self.envs.lock().unwrap().push(envs);

        let attempt =
            self.attempts.lock().unwrap().pop_front().ok_or_else(|| {
                srec_core::CoreError::Other("unexpected aliyunpan attempt".into())
            })?;
        let logs: Vec<JobLogEntry> = attempt.lines.into_iter().map(JobLogEntry::info).collect();
        for entry in &logs {
            context.log_sink.try_send(entry.clone());
            if let Some(tracker) = &tracker {
                tracker.record_line(&entry.message);
            }
        }
        Ok(CommandOutput {
            status: test_exit_status(attempt.exit_ok),
            duration: 0.0,
            logs,
            fatal_error: false,
            last_stats_error: None,
        })
    }

    async fn probe_active_session(
        &self,
        _binary_path: &str,
        config: &AliyunPanConfig,
        _proxy: &ProxyTarget,
        _context: &ProcessorContext,
        _cli_lease: &CliLease,
    ) -> Result<AliyunActiveSession> {
        if let Some(next) = self.sessions.lock().unwrap().pop_front() {
            return next;
        }
        let mut session = self.default_session.lock().unwrap().clone();
        if let Some(explicit) = config
            .drive_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            session.effective_drive_id = explicit.to_owned();
            session.pass_drive_id_flag = true;
        }
        Ok(session)
    }
}

fn make_temp_files(names: &[&str]) -> (tempfile::TempDir, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let paths = names
        .iter()
        .map(|name| {
            let p = dir.path().join(name);
            std::fs::write(&p, format!("payload-{name}")).unwrap();
            p.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

#[tokio::test]
async fn upload_builds_flags_expands_destination_and_removes_sources() {
    let (_dir, files) = make_temp_files(&["a.mp4", "b.mp4"]);
    let runner =
        Arc::new(
            MockAliyunPanCommandRunner::new(vec![MockAttempt {
                exit_ok: true,
                lines: vec![
            format!("[1] 加入上传队列: {}", files[0]),
            format!("[2] 加入上传队列: {}", files[1]),
            format!("[1] 2026-04-01 12:00:00 准备上传: {} => /rec/alice/2026-04/a.mp4", files[0]),
            "[1] 2026-04-01 12:00:01 上传文件成功, 保存到网盘路径: /rec/alice/2026-04/a.mp4"
                .to_string(),
            format!("[2] 2026-04-01 12:00:01 准备上传: {} => /rec/alice/2026-04/b.mp4", files[1]),
            "[2] 2026-04-01 12:00:01 检测到同名文件，跳过上传".to_string(),
            "上传结束, 时间: 1s, 总大小: 20B".to_string(),
        ],
            }])
            .with_session(AliyunActiveSession {
                user_id: "u1".to_string(),
                effective_drive_id: "res-123".to_string(),
                pass_drive_id_flag: true,
            }),
        );

    let mut input = ProcessorInput::new(files.clone(), vec![], "streamer-1", "session-1");
    input.streamer_name = Some("alice".to_string());
    input.session_start = Some(utc_datetime(2026, 4, 1, 12, 0, 0));
    input.config = Some(
        serde_json::json!({
            "config_dir": "/custom/cfg",
            "drive": "resource",
            "destination_root": "/rec/{streamer}/%Y-%m",
            "time_anchor": "session_start",
            "policy": "overwrite",
            "norapid": true,
            "parallel": 4,
            "block_size_kb": 8192,
            "timeout_secs": 90,
            "args": ["--custom"],
            "remove_source_after_upload": true
        })
        .to_string(),
    );

    let mut ctx = ProcessorContext::noop("job-1");
    ctx.has_step_retry = true;
    let out = MockAliyunPanCommandRunner::processor(runner.clone())
        .process(&input, &ctx)
        .await
        .unwrap();

    // Command flags & env
    let commands = runner.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(
        commands[0],
        vec![
            "upload",
            "-ow",
            "-norapid",
            "-driveId",
            "res-123",
            "-p",
            "4",
            "-bs",
            "8192",
            "-timeout",
            "90",
            "-retry",
            "0",
            "--custom",
            files[0].as_str(),
            files[1].as_str(),
            "/rec/alice/2026-04",
        ]
    );
    let envs = runner.envs();
    assert!(
        envs[0]
            .iter()
            .any(|(k, v)| k == crate::aliyunpan::CONFIG_DIR_ENV && v == "/custom/cfg")
    );

    // a.mp4 was uploaded & deleted; b.mp4 was skipped so NOT deleted and passed onward.
    assert!(!Path::new(&files[0]).exists());
    assert!(Path::new(&files[1]).exists());
    assert_eq!(out.outputs, vec![files[1].clone()]);
    assert_eq!(out.uploads.len(), 2);
    assert_eq!(out.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(out.uploads[1].status, UploadItemStatus::Skipped);
    assert_eq!(out.skipped_inputs.len(), 1);
    assert!(out.skipped_inputs[0].passed_on);
}

#[tokio::test]
async fn partial_failure_preserves_confirmed_uploads_and_carry_forward_binds_account_and_drive() {
    let (_dir, files) = make_temp_files(&["ok.mp4", "retry.mp4"]);
    let runner1 = Arc::new(MockAliyunPanCommandRunner::new(vec![MockAttempt {
        exit_ok: true,
        lines: vec![
            format!("[1] 加入上传队列: {}", files[0]),
            format!("[2] 加入上传队列: {}", files[1]),
            "[1] 2026-04-01 12:00:01 上传文件成功, 保存到网盘路径: /rec/ok.mp4".to_string(),
            "[2] 2026-04-01 12:00:02 文件上传结果： 失败！".to_string(),
            "上传结束, 时间: 2s, 总大小: 10B".to_string(),
        ],
    }]));

    let mut input = ProcessorInput::new(files.clone(), vec![], "streamer-1", "session-1");
    input.config = Some(
        serde_json::json!({
            "destination_root": "/rec",
            "max_retries": 1
        })
        .to_string(),
    );

    let out1 = MockAliyunPanCommandRunner::processor(runner1)
        .process(&input, &ProcessorContext::noop("job-1"))
        .await
        .unwrap();
    assert_eq!(out1.failed_inputs.len(), 1);
    assert_eq!(out1.confirmed_uploads.len(), 1);
    assert_eq!(
        out1.confirmed_uploads[&files[0]].account_key.as_deref(),
        Some("uid-1:drive-backup")
    );

    // Retry on the SAME account+drive carries forward ok.mp4 and uploads only retry.mp4.
    let runner2 = Arc::new(MockAliyunPanCommandRunner::new(vec![MockAttempt {
        exit_ok: true,
        lines: vec![
            format!("[1] 加入上传队列: {}", files[1]),
            "[1] 2026-04-01 12:01:00 上传文件成功, 保存到网盘路径: /rec/retry.mp4".to_string(),
            "上传结束, 时间: 1s, 总大小: 10B".to_string(),
        ],
    }]));
    let mut ctx2 = ProcessorContext::noop("job-1");
    ctx2.is_retry = true;
    ctx2.prior_completed_uploads = out1.confirmed_uploads.clone();
    let out2 = MockAliyunPanCommandRunner::processor(runner2.clone())
        .process(&input, &ctx2)
        .await
        .unwrap();
    assert!(out2.failed_inputs.is_empty());
    assert_eq!(
        runner2.commands()[0],
        vec!["upload", "-skip", &files[1], "/rec"]
    );

    // Retry after switching drive fails closed and re-uploads BOTH files.
    let runner3 = Arc::new(
        MockAliyunPanCommandRunner::new(vec![MockAttempt {
            exit_ok: true,
            lines: vec![
                format!("[1] 加入上传队列: {}", files[0]),
                format!("[2] 加入上传队列: {}", files[1]),
                "[1] 上传文件成功, 保存到网盘路径: /rec/ok.mp4".to_string(),
                "[2] 上传文件成功, 保存到网盘路径: /rec/retry.mp4".to_string(),
                "上传结束, 时间: 1s, 总大小: 20B".to_string(),
            ],
        }])
        .with_session(AliyunActiveSession {
            user_id: "uid-1".to_string(),
            effective_drive_id: "drive-resource".to_string(),
            pass_drive_id_flag: false,
        }),
    );
    let out3 = MockAliyunPanCommandRunner::processor(runner3.clone())
        .process(&input, &ctx2)
        .await
        .unwrap();
    assert!(out3.failed_inputs.is_empty());
    assert_eq!(
        runner3.commands()[0],
        vec!["upload", "-skip", &files[0], &files[1], "/rec"]
    );
}

#[tokio::test]
async fn logged_out_and_mid_upload_auth_failure_are_non_retryable() {
    let (_dir, files) = make_temp_files(&["a.mp4", "b.mp4"]);

    // Pre-check logged out -> immediate NonRetryablePipeline without spawning upload.
    let runner = Arc::new(
        MockAliyunPanCommandRunner::new(vec![]).with_session_sequence(vec![Err(
            srec_core::CoreError::NonRetryablePipeline("not signed in".into()),
        )]),
    );
    let input = ProcessorInput::new(files.clone(), vec![], "streamer-1", "session-1");
    let err = MockAliyunPanCommandRunner::processor(runner.clone())
        .process(&input, &ProcessorContext::noop("job-1"))
        .await
        .unwrap_err();
    assert!(matches!(err, srec_core::CoreError::NonRetryablePipeline(_)));
    assert!(runner.commands().is_empty());

    // Mid-batch hard refresh-token revocation across chunks preserves confirmed first chunk and marks rest non-retryable.
    let runner2 = Arc::new(MockAliyunPanCommandRunner::new(vec![
        MockAttempt {
            exit_ok: true,
            lines: vec![
                format!("[1] 加入上传队列: {}", files[0]),
                "[1] 上传文件成功, 保存到网盘路径: /a.mp4".to_string(),
                "上传结束, 时间: 1s, 总大小: 10B".to_string(),
            ],
        },
        MockAttempt {
            exit_ok: false,
            lines: vec!["InvalidParameter.RefreshToken: refresh token expired".to_string()],
        },
    ]));
    let out = MockAliyunPanCommandRunner::processor(runner2)
        .with_upload_args_budget(1)
        .process(&input, &ProcessorContext::noop("job-2"))
        .await
        .unwrap();
    assert!(out.non_retryable);
    assert_eq!(out.confirmed_uploads.len(), 1);
    assert_eq!(out.failed_inputs.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn transient_who_and_access_token_rollover_are_retried() {
    let (_dir, files) = make_temp_files(&["a.mp4"]);
    let runner = Arc::new(
        MockAliyunPanCommandRunner::new(vec![
            MockAttempt {
                exit_ok: false,
                lines: vec!["AccessTokenInvalid: token has expired".to_string()],
            },
            MockAttempt {
                exit_ok: true,
                lines: vec![
                    format!("[1] 加入上传队列: {}", files[0]),
                    "[1] 上传文件成功, 保存到网盘路径: /a.mp4".to_string(),
                    "上传结束, 时间: 1s, 总大小: 10B".to_string(),
                ],
            },
        ])
        .with_session_sequence(vec![
            Err(srec_core::CoreError::Other("502 Bad Gateway".into())),
            Ok(AliyunActiveSession {
                user_id: "uid-1".to_string(),
                effective_drive_id: "drive-backup".to_string(),
                pass_drive_id_flag: false,
            }),
            Ok(AliyunActiveSession {
                user_id: "uid-1".to_string(),
                effective_drive_id: "drive-backup".to_string(),
                pass_drive_id_flag: false,
            }),
        ]),
    );
    let input = ProcessorInput::new(files.clone(), vec![], "streamer-1", "session-1");
    let out = MockAliyunPanCommandRunner::processor(runner.clone())
        .process(&input, &ProcessorContext::noop("job-retry"))
        .await
        .unwrap();
    assert!(out.failed_inputs.is_empty());
    assert!(!out.non_retryable);
    assert_eq!(runner.commands().len(), 2);
}

#[tokio::test]
async fn empty_drive_id_fails_closed_and_auto_rename_carries_forward_within_dir() {
    let (_dir, files) = make_temp_files(&["a.mp4", "b.mp4"]);
    let fp_a = super::super::upload_fs::local_file_fingerprint(std::path::Path::new(&files[0]))
        .await
        .unwrap();

    // 1. Empty effective_drive_id must not produce a reusable account key.
    let empty_drive_session = AliyunActiveSession {
        user_id: "uid-1".to_string(),
        effective_drive_id: String::new(),
        pass_drive_id_flag: false,
    };
    let runner_empty = Arc::new(
        MockAliyunPanCommandRunner::new(vec![MockAttempt {
            exit_ok: true,
            lines: vec![
                format!("[1] 加入上传队列: {}", files[0]),
                format!("[2] 加入上传队列: {}", files[1]),
                "[1] 上传文件成功, 保存到网盘路径: /rec/a.mp4".to_string(),
                "[2] 上传文件成功, 保存到网盘路径: /rec/b.mp4".to_string(),
                "上传结束, 时间: 1s, 总大小: 20B".to_string(),
            ],
        }])
        .with_session(empty_drive_session),
    );
    let mut input = ProcessorInput::new(files.clone(), vec![], "streamer-1", "session-1");
    input.config = Some(r#"{"destination_root":"/rec","policy":"auto_rename"}"#.to_string());
    let mut ctx_empty = ProcessorContext::noop("job-empty-drive");
    ctx_empty.is_retry = true;
    ctx_empty.prior_completed_uploads.insert(
        files[0].clone(),
        ConfirmedUpload::from_account(
            "/rec/a.mp4".to_string(),
            &UploadAccount::Key("uid-1:".to_string()),
            fp_a,
        ),
    );
    let _ = MockAliyunPanCommandRunner::processor(runner_empty.clone())
        .process(&input, &ctx_empty)
        .await
        .unwrap();
    assert_eq!(
        runner_empty.commands()[0],
        vec!["upload", &files[0], &files[1], "/rec"]
    );

    // 2. Under AutoRename, a prior upload renamed within `/rec` carries forward
    // and preserves its auto-renamed remote path; a path in another dir does not.
    let runner_renamed = Arc::new(MockAliyunPanCommandRunner::new(vec![MockAttempt {
        exit_ok: true,
        lines: vec![
            format!("[1] 加入上传队列: {}", files[1]),
            "[1] 上传文件成功, 保存到网盘路径: /rec/b.mp4".to_string(),
            "上传结束, 时间: 1s, 总大小: 10B".to_string(),
        ],
    }]));
    let mut ctx_renamed = ProcessorContext::noop("job-auto-rename");
    ctx_renamed.is_retry = true;
    ctx_renamed.prior_completed_uploads.insert(
        files[0].clone(),
        ConfirmedUpload::from_account(
            "/rec/a_20261130.mp4".to_string(),
            &UploadAccount::Key("uid-1:drive-backup".to_string()),
            fp_a,
        ),
    );
    let out = MockAliyunPanCommandRunner::processor(runner_renamed.clone())
        .process(&input, &ctx_renamed)
        .await
        .unwrap();
    assert_eq!(
        runner_renamed.commands()[0],
        vec!["upload", &files[1], "/rec"]
    );
    assert_eq!(
        out.uploads
            .iter()
            .find(|item| item.local_path == files[0])
            .and_then(|item| item.remote_path.as_deref()),
        Some("/rec/a_20261130.mp4")
    );

    assert!(is_direct_child_of_remote_dir("/rec/a_1.mp4", "/rec"));
    assert!(is_direct_child_of_remote_dir("/a_1.mp4", "/"));
    assert!(!is_direct_child_of_remote_dir("/rec/sub/a_1.mp4", "/rec"));
    assert!(!is_direct_child_of_remote_dir("/rec2/a_1.mp4", "/rec"));
}

#[tokio::test]
async fn config_validation_rejects_invalid_tuning_and_duplicate_filenames() {
    let (_dir, files) = make_temp_files(&["a.mp4"]);
    for invalid_cfg in [
        r#"{"parallel": 0}"#,
        r#"{"parallel": 25}"#,
        r#"{"block_size_kb": 0}"#,
        r#"{"timeout_secs": 0}"#,
    ] {
        let runner = Arc::new(MockAliyunPanCommandRunner::new(vec![]));
        let mut input = ProcessorInput::new(files.clone(), vec![], "streamer-1", "session-1");
        input.config = Some(invalid_cfg.to_string());

        let err = MockAliyunPanCommandRunner::processor(runner.clone())
            .process(&input, &ProcessorContext::noop("job-1"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, srec_core::CoreError::Validation(_)),
            "{invalid_cfg}: {err}"
        );
        assert!(runner.commands().is_empty());
    }

    let dup_dir = tempfile::tempdir().unwrap();
    let sub_a = dup_dir.path().join("a");
    let sub_b = dup_dir.path().join("b");
    std::fs::create_dir_all(&sub_a).unwrap();
    std::fs::create_dir_all(&sub_b).unwrap();
    let file_a = sub_a.join("clip.mp4");
    let file_b = sub_b.join("clip.mp4");
    std::fs::write(&file_a, b"a").unwrap();
    std::fs::write(&file_b, b"b").unwrap();

    let runner = Arc::new(MockAliyunPanCommandRunner::new(vec![]));
    let input = ProcessorInput::new(
        vec![
            file_a.to_string_lossy().into_owned(),
            file_b.to_string_lossy().into_owned(),
        ],
        vec![],
        "streamer-1",
        "session-1",
    );
    let err = MockAliyunPanCommandRunner::processor(runner.clone())
        .process(&input, &ProcessorContext::noop("job-2"))
        .await
        .unwrap_err();
    assert!(matches!(err, srec_core::CoreError::Validation(_)), "{err}");
    assert!(runner.commands().is_empty());
}

#[test]
fn resolve_target_drive_maps_backup_resource_and_explicit_id() {
    let snapshot = crate::aliyunpan::AliyunConfigSnapshot {
        user_id: Some("u1".to_string()),
        nickname: Some("alice".to_string()),
        active_drive_id: Some("res-2".to_string()),
        drives: vec![
            crate::aliyunpan::AliyunDriveInfo {
                drive_id: "backup-1".to_string(),
                drive_name: "备份盘".to_string(),
                drive_tag: "File".to_string(),
            },
            crate::aliyunpan::AliyunDriveInfo {
                drive_id: "res-2".to_string(),
                drive_name: "资源库".to_string(),
                drive_tag: "Resource".to_string(),
            },
        ],
    };

    let cfg_default = AliyunPanConfig::default();
    assert_eq!(
        resolve_target_drive(&cfg_default, &snapshot).unwrap(),
        ("res-2".to_string(), false)
    );

    let cfg_backup = AliyunPanConfig {
        drive: AliyunPanDrive::Backup,
        ..Default::default()
    };
    assert_eq!(
        resolve_target_drive(&cfg_backup, &snapshot).unwrap(),
        ("backup-1".to_string(), true)
    );

    let cfg_resource = AliyunPanConfig {
        drive: AliyunPanDrive::Resource,
        ..Default::default()
    };
    assert_eq!(
        resolve_target_drive(&cfg_resource, &snapshot).unwrap(),
        ("res-2".to_string(), true)
    );

    let cfg_explicit = AliyunPanConfig {
        drive: AliyunPanDrive::Resource,
        drive_id: Some("custom-99".to_string()),
        ..Default::default()
    };
    assert_eq!(
        resolve_target_drive(&cfg_explicit, &snapshot).unwrap(),
        ("custom-99".to_string(), true)
    );

    let empty_snapshot = crate::aliyunpan::AliyunConfigSnapshot::default();
    assert!(matches!(
        resolve_target_drive(&cfg_resource, &empty_snapshot),
        Err(srec_core::CoreError::NonRetryablePipeline(_))
    ));
}
