//! What the tray icon shows. This process decides the texts and state, the
//! shell draws them.

use rust_srec::backend::{ActiveRecordings, RecordedStreamer};
use serde::Serialize;

use crate::host::{HostState, lock};
use crate::i18n::{DesktopLocale, t_str_in};
use crate::protocol::Event;

fn format_speed_bytes_per_sec(bytes_per_sec: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    if bytes_per_sec < 1024 {
        format!("{bytes_per_sec} B/s")
    } else if bytes_per_sec < 1024 * 1024 {
        let kb = bytes_per_sec as f64 / KIB;
        if kb >= 10.0 {
            format!("{kb:.0} KB/s")
        } else {
            format!("{kb:.1} KB/s")
        }
    } else if bytes_per_sec < 1024 * 1024 * 1024 {
        let mb = bytes_per_sec as f64 / MIB;
        format!("{mb:.1} MB/s")
    } else {
        let gb = bytes_per_sec as f64 / GIB;
        format!("{gb:.2} GB/s")
    }
}

fn format_tray_tooltip(
    recordings: &ActiveRecordings,
    shutting_down: bool,
    locale: DesktopLocale,
) -> String {
    if shutting_down {
        return if recordings.count > 0 {
            t_str_in!(locale, "tray.tooltip.finalizing")
        } else {
            t_str_in!(locale, "tray.tooltip.exiting")
        };
    }

    let count = recordings.count.to_string();
    let speed = format_speed_bytes_per_sec(recordings.total_speed_bytes_per_sec);
    match (recordings.count, recordings.total_speed_bytes_per_sec) {
        (0, _) => t_str_in!(locale, "tray.tooltip.idle"),
        (1, 0) => t_str_in!(locale, "tray.tooltip.recording_one"),
        (1, _) => t_str_in!(
            locale,
            "tray.tooltip.recording_one_speed",
            speed = speed.as_str()
        ),
        (_, 0) => t_str_in!(
            locale,
            "tray.tooltip.recording_other",
            count = count.as_str()
        ),
        (_, _) => t_str_in!(
            locale,
            "tray.tooltip.recording_other_speed",
            count = count.as_str(),
            speed = speed.as_str()
        ),
    }
}

/// Without the speed: a menu has to be replaced to change a text in it, which
/// closes it on some desktops.
fn format_tray_status_label(count: usize, shutting_down: bool, locale: DesktopLocale) -> String {
    if shutting_down {
        return t_str_in!(locale, "tray.status.finalizing");
    }
    match count {
        0 => t_str_in!(locale, "tray.status.idle"),
        1 => t_str_in!(locale, "tray.status.recording_one"),
        _ => {
            let count = count.to_string();
            t_str_in!(
                locale,
                "tray.status.recording_other",
                count = count.as_str()
            )
        }
    }
}

struct RenderedTrayStatus {
    recording: bool,
    tooltip: String,
    status_label: String,
}

fn render_tray_status(
    remote_host: Option<&str>,
    recordings: &ActiveRecordings,
    shutting_down: bool,
    locale: DesktopLocale,
) -> RenderedTrayStatus {
    match remote_host {
        Some(host) => RenderedTrayStatus {
            recording: false,
            tooltip: if shutting_down {
                t_str_in!(locale, "tray.tooltip.exiting")
            } else {
                t_str_in!(locale, "tray.tooltip.remote", host = host)
            },
            status_label: if shutting_down {
                t_str_in!(locale, "tray.status.exiting")
            } else {
                t_str_in!(locale, "tray.status.remote", host = host)
            },
        },
        None => RenderedTrayStatus {
            recording: recordings.count > 0,
            tooltip: format_tray_tooltip(recordings, shutting_down, locale),
            status_label: format_tray_status_label(recordings.count, shutting_down, locale),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayMenuLabels {
    show_hide: String,
    /// `None` in remote mode, where the recordings are on another machine.
    open_recordings: Option<String>,
    open_logs: String,
    open_data: String,
    check_updates: String,
    quit: String,
}

impl TrayMenuLabels {
    fn new(locale: DesktopLocale, local: bool) -> Self {
        Self {
            show_hide: t_str_in!(locale, "tray.menu.show_hide"),
            open_recordings: local.then(|| t_str_in!(locale, "tray.menu.open_recordings")),
            open_logs: t_str_in!(locale, "tray.menu.open_logs"),
            open_data: t_str_in!(locale, "tray.menu.open_data"),
            check_updates: t_str_in!(locale, "tray.menu.check_updates"),
            quit: t_str_in!(locale, "tray.menu.quit"),
        }
    }
}

/// A streamer that is being recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StreamerEntry {
    id: String,
    name: String,
    avatar_url: Option<String>,
    /// In milliseconds.
    started_at: i64,
    size_bytes: u64,
}

impl From<&RecordedStreamer> for StreamerEntry {
    fn from(streamer: &RecordedStreamer) -> Self {
        Self {
            id: streamer.id.clone(),
            name: streamer.name.clone(),
            avatar_url: streamer.avatar_url.clone(),
            started_at: streamer.started_at_ms,
            size_bytes: streamer.size_bytes,
        }
    }
}

/// Everything the shell needs to draw the tray icon and its menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TraySnapshot {
    recording: bool,
    tooltip: String,
    status: String,
    /// What is being recorded, for the menu.
    streamers: Vec<StreamerEntry>,
    menu: TrayMenuLabels,
}

pub(crate) struct TrayState {
    remote_host: Option<String>,
    recordings: ActiveRecordings,
    locale: DesktopLocale,
    shutting_down: bool,
    /// What the shell shows now.
    sent: Option<TraySnapshot>,
}

impl TrayState {
    pub(crate) fn new(remote_host: Option<String>, locale: DesktopLocale) -> Self {
        Self {
            remote_host,
            recordings: ActiveRecordings::default(),
            locale,
            shutting_down: false,
            sent: None,
        }
    }

    /// Record the current activity. Ignored once the host is shutting down, so
    /// a late progress event does not replace that state.
    pub(crate) fn set_activity(&mut self, recordings: ActiveRecordings) {
        if !self.shutting_down {
            self.recordings = recordings;
        }
    }

    pub(crate) fn set_shutting_down(&mut self, recordings: ActiveRecordings) {
        self.shutting_down = true;
        self.recordings = recordings;
    }

    pub(crate) fn set_locale(&mut self, locale: DesktopLocale) {
        self.locale = locale;
    }

    /// The snapshot to send, or `None` when the shell already shows it.
    fn take_change(&mut self) -> Option<TraySnapshot> {
        let status = render_tray_status(
            self.remote_host.as_deref(),
            &self.recordings,
            self.shutting_down,
            self.locale,
        );
        let snapshot = TraySnapshot {
            recording: status.recording,
            tooltip: status.tooltip,
            status: status.status_label,
            // Their pages are closed while the app is closing.
            streamers: if self.shutting_down {
                Vec::new()
            } else {
                self.recordings.streamers.iter().map(Into::into).collect()
            },
            menu: TrayMenuLabels::new(self.locale, self.remote_host.is_none()),
        };
        if self.sent.as_ref() == Some(&snapshot) {
            return None;
        }
        self.sent = Some(snapshot.clone());
        Some(snapshot)
    }
}

impl HostState {
    /// Change the tray state and tell the shell when that changes what it shows.
    pub(crate) fn update_tray(&self, change: impl FnOnce(&mut TrayState)) {
        // Sent under the lock, so two updates reach the shell in order.
        let mut tray = lock(&self.tray);
        change(&mut tray);
        if let Some(snapshot) = tray.take_change()
            && !self.emit(&Event::Tray(snapshot))
        {
            // Sent again with the next update.
            tray.sent = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recordings(names: &[&str], total_speed_bytes_per_sec: u64) -> ActiveRecordings {
        ActiveRecordings {
            count: names.len(),
            total_speed_bytes_per_sec,
            streamers: names
                .iter()
                .map(|name| RecordedStreamer {
                    id: format!("id-{name}"),
                    name: (*name).to_string(),
                    avatar_url: None,
                    started_at_ms: 0,
                    size_bytes: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn language_switch_during_a_recording_translates_the_tray() {
        let mut tray = TrayState::new(None, DesktopLocale::En);
        let idle = tray.take_change().expect("first snapshot");
        assert!(!idle.recording);
        assert_eq!(idle.tooltip, "Rust-Srec — Idle");
        assert_eq!(idle.status, "Idle — No active recordings");
        assert_eq!(idle.menu.quit, "Quit");

        tray.set_activity(recordings(&["a", "b"], 2 * 1024 * 1024));
        let recording = tray.take_change().expect("recording snapshot");
        assert!(recording.recording);
        assert_eq!(recording.status, "Recording: 2 streams");
        assert_eq!(recording.streamers.len(), 2);
        assert_eq!(
            recording.tooltip,
            "Rust-Srec — Recording 2 streams (2.0 MB/s)"
        );

        tray.set_locale(DesktopLocale::ZhCn);
        let translated = tray.take_change().expect("translated snapshot");
        assert!(translated.recording);
        assert_eq!(translated.status, "正在录制：2 个直播流");
        assert_eq!(
            translated.tooltip,
            "Rust-Srec — 正在录制 2 个直播流 (2.0 MB/s)"
        );
        assert_eq!(translated.menu.quit, "退出");

        // Nothing is sent for a change that was undone again.
        tray.set_locale(DesktopLocale::En);
        tray.set_locale(DesktopLocale::ZhCn);
        assert_eq!(tray.take_change(), None);
    }

    #[test]
    fn remote_mode_names_the_server_and_offers_no_recordings_folder() {
        let mut tray = TrayState::new(
            Some("srec.example.com:12555".to_string()),
            DesktopLocale::En,
        );
        let remote = tray.take_change().expect("first snapshot");
        assert_eq!(
            remote.tooltip,
            "Rust-Srec — Remote (srec.example.com:12555)"
        );
        assert_eq!(remote.status, "Remote: srec.example.com:12555");
        assert_eq!(remote.menu.open_recordings, None);
    }

    #[test]
    fn progress_that_arrives_while_shutting_down_does_not_replace_that_state() {
        let mut tray = TrayState::new(None, DesktopLocale::En);
        tray.set_activity(recordings(&["a"], 0));
        tray.set_shutting_down(recordings(&["a"], 0));
        let finalizing = tray.take_change().expect("shutdown snapshot");
        assert_eq!(finalizing.status, "Finalizing recordings...");
        assert_eq!(
            finalizing.tooltip,
            "Rust-Srec — Finalizing recordings before exit..."
        );

        tray.set_activity(recordings(&["a"], 4096));
        assert_eq!(tray.take_change(), None);

        tray.set_locale(DesktopLocale::ZhCn);
        let translated = tray.take_change().expect("translated snapshot");
        assert_eq!(translated.status, "正在保存录制…");
    }
}
