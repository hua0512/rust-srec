//! Runs the real program and talks to it over its standard streams, as the
//! desktop shell does.

use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Creating a database is bound by the disk's sync speed, so this is far above
/// what a run normally takes.
const STEP_TIMEOUT: Duration = Duration::from_secs(120);

struct Host {
    child: Child,
    requests: Option<ChildStdin>,
    messages: Lines<BufReader<ChildStdout>>,
    /// Events that arrived while the test waited for something else.
    events: Vec<Value>,
    next_id: u64,
}

impl Host {
    fn start(data_dir: &Path) -> Self {
        Self::start_with(data_dir, |_| {})
    }

    fn start_with(data_dir: &Path, configure: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rust-srec-desktop-host"));
        command
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--log-dir")
            .arg(data_dir.join("logs"))
            .env("RUST_SREC_LICENSE_OFFLINE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for variable in [
            "JWT_SECRET",
            "RUST_SREC_LOCALE",
            "RUST_LOG",
            // Requests to the machine itself must not go through a proxy.
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env_remove(variable);
        }
        configure(&mut command);
        let mut child = command.spawn().expect("start the host");
        let requests = child.stdin.take();
        let messages = BufReader::new(child.stdout.take().expect("host stdout")).lines();
        Self {
            child,
            requests,
            messages,
            events: Vec::new(),
            next_id: 0,
        }
    }

    /// The next message. Fails on a line that is not one, because anything else
    /// on this stream would break the shell.
    async fn next_message(&mut self) -> Value {
        let line = tokio::time::timeout(STEP_TIMEOUT, self.messages.next_line())
            .await
            .expect("the host went quiet")
            .expect("read from the host")
            .expect("the host closed its output");
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error} in {line:?}"))
    }

    /// The payload of the next `name` event.
    async fn event(&mut self, name: &str) -> Value {
        if let Some(position) = self.events.iter().position(|event| event["event"] == name) {
            return self.events.remove(position)["payload"].take();
        }
        loop {
            let mut message = self.next_message().await;
            if message["event"] == name {
                return message["payload"].take();
            }
            let unexpected = match name {
                "boot-failed" => "ready",
                _ => "boot-failed",
            };
            assert_ne!(message["event"], unexpected, "{message}");
            self.events.push(message);
        }
    }

    async fn send(&mut self, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        let mut line =
            serde_json::to_vec(&json!({ "id": self.next_id, "method": method, "params": params }))
                .expect("encode request");
        line.push(b'\n');
        self.requests
            .as_mut()
            .expect("requests are still open")
            .write_all(&line)
            .await
            .expect("write to the host");
        self.next_id
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send(method, params).await;
        loop {
            let mut message = self.next_message().await;
            if message["id"] != id {
                self.events.push(message);
                continue;
            }
            return match message.get("error") {
                Some(error) => Err(error.as_str().expect("error text").to_owned()),
                None => Ok(message["ok"].take()),
            };
        }
    }

    /// Wait for the process to end, reading what it still sends.
    async fn exit(mut self) -> ExitStatus {
        tokio::time::timeout(STEP_TIMEOUT, async {
            while self
                .messages
                .next_line()
                .await
                .expect("read from the host")
                .is_some()
            {}
            self.child.wait().await.expect("wait for the host")
        })
        .await
        .expect("the host did not exit")
    }

    async fn shut_down(mut self) -> ExitStatus {
        self.send("shutdown", Value::Null).await;
        self.exit().await
    }
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("build HTTP client")
}

async fn api_status(url: &str, access_token: &str) -> u16 {
    http()
        .get(format!("{url}/api/auth/sessions"))
        .bearer_auth(access_token)
        .send()
        .await
        .expect("request the API")
        .status()
        .as_u16()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("no {field} in {value}"))
}

#[tokio::test]
async fn a_page_opened_before_a_restart_keeps_its_address_and_session() {
    let data_dir = tempfile::tempdir().expect("create data dir");

    let mut host = Host::start(data_dir.path());
    let listening = host.event("listening").await;
    let url = text(&listening, "url").to_owned();
    // Asked before the backend is up, and answered once it is.
    let session = host
        .call("desktop_auto_login", Value::Null)
        .await
        .expect("sign in without a password");
    let token = text(&session, "accessToken").to_owned();
    host.event("ready").await;
    assert_eq!(api_status(&url, &token).await, 200);
    assert_eq!(api_status(&url, "invalid").await, 401);

    let settings = host
        .call("get_desktop_settings", Value::Null)
        .await
        .expect("read settings");
    assert_eq!(
        Path::new(text(&settings, "outputDir")),
        data_dir.path().join("output")
    );
    assert_eq!(host.shut_down().await.code(), Some(0));

    let port = url.rsplit(':').next().expect("port").to_owned();
    let mut host = Host::start_with(data_dir.path(), |command| {
        command.args(["--port", &port]);
    });
    assert_eq!(text(&host.event("listening").await, "url"), url);
    host.event("ready").await;
    assert_eq!(api_status(&url, &token).await, 200);
}

#[tokio::test]
async fn a_new_installation_is_set_up_once_and_records_into_the_chosen_folder() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let videos = tempfile::tempdir().expect("create videos dir");
    let start = || {
        Host::start_with(data_dir.path(), |command| {
            command.arg("--videos-dir").arg(videos.path());
        })
    };
    let own_folder = videos.path().join("Rust-Srec");
    let chosen = videos.path().join("streams/live");

    let mut host = start();
    let listening = host.event("listening").await;
    assert_eq!(listening["settings"]["setupDone"], false);
    host.event("ready").await;
    let settings = host.call("get_desktop_settings", Value::Null).await;
    assert_eq!(
        settings.expect("settings")["outputDir"],
        json!(own_folder.clone())
    );
    assert!(!own_folder.exists());

    host.call("set_recordings_folder", json!({ "path": "relative" }))
        .await
        .expect_err("not an absolute path");
    host.call("set_recordings_folder", json!({ "path": chosen }))
        .await
        .expect("choose a folder");
    host.call("finish_setup", Value::Null)
        .await
        .expect("finish the setup");
    assert!(chosen.is_dir());
    assert!(!own_folder.exists());

    // A start that fails still names the folder, for the page about it.
    let mut second = start();
    second.event("boot-failed").await;
    let usage = second
        .call("disk_usage", json!({ "of": "recordings" }))
        .await
        .expect("measure the disk");
    // A container may have no listed disk under its temp folder.
    if !usage.is_null() {
        assert_eq!(usage["recordings"]["path"], json!(chosen));
    }
    assert_eq!(second.shut_down().await.code(), Some(0));
    assert_eq!(host.shut_down().await.code(), Some(0));

    let mut host = start();
    assert_eq!(host.event("listening").await["settings"]["setupDone"], true);
}

#[tokio::test]
async fn password_sign_in_needs_a_password_and_ends_automatic_sessions() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let mut host = Host::start(data_dir.path());
    let url = text(&host.event("listening").await, "url").to_owned();
    host.event("ready").await;
    let session = host
        .call("desktop_auto_login", Value::Null)
        .await
        .expect("sign in without a password");

    let require_login = json!({ "settings": { "requireLogin": true } });
    host.call("update_desktop_settings", require_login.clone())
        .await
        .expect_err("the account has no password yet");
    host.call(
        "set_desktop_password",
        json!({ "password": "a-new-Passw0rd" }),
    )
    .await
    .expect("set the first password");
    host.call("update_desktop_settings", require_login)
        .await
        .expect("require the password");

    assert_eq!(host.event("settings-updated").await["requireLogin"], true);
    assert_eq!(api_status(&url, text(&session, "accessToken")).await, 401);
    assert_eq!(
        host.call("desktop_auto_login", Value::Null).await,
        Ok(Value::Null)
    );
    // Another copy of the app can still tell that this is a server to use.
    let check = host
        .call("test_remote_backend_connection", json!({ "url": url }))
        .await
        .expect("test the address");
    assert_eq!(check["healthy"], true, "{check}");
}

#[tokio::test]
async fn a_second_host_on_the_same_database_says_so_and_leaves_the_first_running() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let mut first = Host::start(data_dir.path());
    first.event("ready").await;

    let mut second = Host::start(data_dir.path());
    let failure = second.event("boot-failed").await;
    assert_eq!(failure["stage"], "database");
    assert_eq!(failure["kind"], "database_busy");
    // The recovery page can still ask for the settings.
    second
        .call("get_desktop_settings", Value::Null)
        .await
        .expect("read settings");
    assert_eq!(second.shut_down().await.code(), Some(0));

    first
        .call("desktop_auto_login", Value::Null)
        .await
        .expect("the first host still works");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_crash_during_the_start_is_reported() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    // A system without any certificates.
    let mut host = Host::start_with(data_dir.path(), |command| {
        command
            .env("SSL_CERT_FILE", data_dir.path().join("none.pem"))
            .env("SSL_CERT_DIR", data_dir.path().join("none"));
    });
    let failure = host.event("boot-failed").await;
    assert_eq!(failure["kind"], "service_failed", "{failure}");
    assert_eq!(host.shut_down().await.code(), Some(0));
}

#[tokio::test]
async fn remote_mode_opens_no_database_and_refuses_paths_of_the_other_machine() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    std::fs::write(
        data_dir.path().join("desktop_settings.json"),
        r#"{ "backendMode": "remote", "remoteUrl": "https://srec.example.com/api/" }"#,
    )
    .expect("write settings");

    let mut host = Host::start(data_dir.path());
    let listening = host.event("listening").await;
    assert_eq!(listening["mode"], "remote");
    assert_eq!(listening["url"], "https://srec.example.com");
    host.event("ready").await;
    host.call(
        "open_directory_in_explorer",
        json!({ "path": data_dir.path() }),
    )
    .await
    .expect_err("the folder is on another machine");
    assert!(!data_dir.path().join("srec.db").exists());

    host.call("switch_to_local_backend", Value::Null)
        .await
        .expect("store local mode");
    assert_eq!(host.shut_down().await.code(), Some(0));
    let mut host = Host::start(data_dir.path());
    assert_eq!(host.event("listening").await["mode"], "local");
}

#[tokio::test]
async fn a_shell_that_stops_reading_the_log_and_crashes_disturbs_nothing() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let mut host = Host::start_with(data_dir.path(), |command| {
        // Far more than a pipe holds.
        command.env("RUST_LOG", "trace").stderr(Stdio::piped());
    });
    host.event("ready").await;

    drop(host.child.stderr.take());
    host.requests = None;
    host.event("drain").await;

    // The app opened again while the process of the crashed one still stops.
    let mut next = Host::start(data_dir.path());
    next.event("ready").await;
    assert_eq!(host.exit().await.code(), Some(0));
}

#[tokio::test]
async fn a_request_to_stop_during_the_start_ends_it() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let mut host = Host::start(data_dir.path());
    host.event("listening").await;

    assert_eq!(host.shut_down().await.code(), Some(0));
}

#[cfg(unix)]
#[tokio::test]
async fn the_host_finishes_cleanly_when_the_system_shuts_down() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let mut host = Host::start(data_dir.path());
    host.event("ready").await;

    let pid = libc::pid_t::try_from(host.child.id().expect("running host")).expect("valid pid");
    // SAFETY: the child has not been waited for, so its PID is still its own.
    let terminate = || assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    terminate();
    host.event("drain").await;
    // A second signal must not cut the drain short.
    terminate();

    assert_eq!(host.exit().await.code(), Some(0));
}

/// Earlier versions wrote the same entry, so its name decides whether an
/// upgrade changes it or adds a second one.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn starting_with_the_computer_updates_the_entry_of_earlier_versions() {
    let data_dir = tempfile::tempdir().expect("create data dir");
    let home = tempfile::tempdir().expect("create home dir");
    let entry = home.path().join(".config/autostart/rust-srec.desktop");
    std::fs::create_dir_all(entry.parent().expect("autostart folder")).expect("create folder");
    std::fs::write(
        &entry,
        "[Desktop Entry]\nExec=/opt/rust-srec_0.1.0.AppImage\n",
    )
    .expect("write the entry of an earlier version");
    let mut host = Host::start_with(data_dir.path(), |command| {
        command
            .env("HOME", home.path())
            .args(["--app-path", "/opt/My Apps/rust-srec"]);
    });

    let command = || {
        let entry = std::fs::read_to_string(&entry).ok()?;
        let command = entry.lines().find_map(|line| line.strip_prefix("Exec="))?;
        Some(command.trim_end().to_owned())
    };

    let settings = host.call("get_desktop_settings", Value::Null).await;
    assert_eq!(settings.expect("settings")["loginStart"], "window");
    let app = "\"/opt/My Apps/rust-srec\"";
    assert_eq!(command().as_deref(), Some(app));

    for (start, expected) in [
        ("nothing", None),
        ("tray", Some(format!("{app} --minimized"))),
        ("window", Some(app.to_owned())),
    ] {
        assert_eq!(
            host.call("set_login_start", json!({ "start": start }))
                .await,
            Ok(json!(start))
        );
        assert_eq!(command(), expected);
    }
}
