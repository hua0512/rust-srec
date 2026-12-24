//! What the tray icon shows. This process decides the texts and state, the
//! shell draws them.

use rust_srec::backend::ActiveRecordingSummary;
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

macro_rules! format_recording_summary {
    (
        $locale:expr,
        $summary:expr,
        $idle:literal,
        $one:literal,
        $one_speed:literal,
        $other:literal,
        $other_speed:literal
    ) => {
        match ($summary.active_count, $summary.total_speed_bytes_per_sec) {
            (0, _) => t_str_in!($locale, $idle),
            (1, 0) => t_str_in!($locale, $one),
            (1, speed) => {
                let speed = format_speed_bytes_per_sec(speed);
                t_str_in!($locale, $one_speed, speed = speed.as_str())
            }
            (count, 0) => {
                let count = count.to_string();
                t_str_in!($locale, $other, count = count.as_str())
            }
            (count, speed) => {
                let count = count.to_string();
                let speed = format_speed_bytes_per_sec(speed);
                t_str_in!(
                    $locale,
                    $other_speed,
                    count = count.as_str(),
                    speed = speed.as_str()
                )
            }
        }
    };
}

fn format_tray_tooltip(
    summary: ActiveRecordingSummary,
    shutting_down: bool,
    locale: DesktopLocale,
) -> String {
    if shutting_down {
        return if summary.active_count > 0 {
            t_str_in!(locale, "tray.tooltip.finalizing")
        } else {
            t_str_in!(locale, "tray.tooltip.exiting")
        };
    }

    format_recording_summary!(
        locale,
        summary,
        "tray.tooltip.idle",
        "tray.tooltip.recording_one",
        "tray.tooltip.recording_one_speed",
        "tray.tooltip.recording_other",
        "tray.tooltip.recording_other_speed"
    )
}

fn format_tray_status_label(
    summary: ActiveRecordingSummary,
    shutting_down: bool,
    locale: DesktopLocale,
) -> String {
    if shutting_down {
        return t_str_in!(locale, "tray.status.finalizing");
    }

    format_recording_summary!(
        locale,
        summary,
        "tray.status.idle",
        "tray.status.recording_one",
        "tray.status.recording_one_speed",
        "tray.status.recording_other",
        "tray.status.recording_other_speed"
    )
}

struct RenderedTrayStatus {
    recording: bool,
    tooltip: String,
    status_label: String,
}

fn render_tray_status(
    remote_host: Option<&str>,
    summary: ActiveRecordingSummary,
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
            recording: summary.active_count > 0,
            tooltip: format_tray_tooltip(summary, shutting_down, locale),
            status_label: format_tray_status_label(summary, shutting_down, locale),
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

/// Everything the shell needs to draw the tray icon and its menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TraySnapshot {
    recording: bool,
    tooltip: String,
    status: String,
    menu: TrayMenuLabels,
}

pub(crate) struct TrayState {
    remote_host: Option<String>,
    summary: ActiveRecordingSummary,
    locale: DesktopLocale,
    shutting_down: bool,
    /// What the shell shows now.
    sent: Option<TraySnapshot>,
}

impl TrayState {
    pub(crate) fn new(remote_host: Option<String>, locale: DesktopLocale) -> Self {
        Self {
            remote_host,
            summary: ActiveRecordingSummary {
                active_count: 0,
                total_speed_bytes_per_sec: 0,
            },
            locale,
            shutting_down: false,
            sent: None,
        }
    }

    /// Record the current activity. Ignored once the host is shutting down, so
    /// a late progress event does not replace that state.
    pub(crate) fn set_activity(&mut self, summary: ActiveRecordingSummary) {
        if !self.shutting_down {
            self.summary = summary;
        }
    }

    pub(crate) fn set_shutting_down(&mut self, active_count: usize) {
        self.shutting_down = true;
        self.summary = ActiveRecordingSummary {
            active_count,
            total_speed_bytes_per_sec: 0,
        };
    }

    pub(crate) fn set_locale(&mut self, locale: DesktopLocale) {
        self.locale = locale;
    }

    /// The snapshot to send, or `None` when the shell already shows it.
    fn take_change(&mut self) -> Option<TraySnapshot> {
        let status = render_tray_status(
            self.remote_host.as_deref(),
            self.summary,
            self.shutting_down,
            self.locale,
        );
        let snapshot = TraySnapshot {
            recording: status.recording,
            tooltip: status.tooltip,
            status: status.status_label,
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
        if let Some(snapshot) = tray.take_change() {
            self.emit(&Event::Tray(snapshot));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(active_count: usize, total_speed_bytes_per_sec: u64) -> ActiveRecordingSummary {
        ActiveRecordingSummary {
            active_count,
            total_speed_bytes_per_sec,
        }
    }

    #[test]
    fn language_switch_during_a_recording_translates_every_text() {
        let mut tray = TrayState::new(None, DesktopLocale::En);
        let idle = tray.take_change().expect("first snapshot");
        assert!(!idle.recording);
        assert_eq!(idle.tooltip, "Rust-Srec — Idle");
        assert_eq!(idle.status, "Idle — No active recordings");
        assert_eq!(idle.menu.quit, "Quit");

        tray.set_activity(summary(2, 2 * 1024 * 1024));
        let recording = tray.take_change().expect("recording snapshot");
        assert!(recording.recording);
        assert_eq!(recording.status, "Recording: 2 streams (2.0 MB/s)");
        assert_eq!(
            recording.tooltip,
            "Rust-Srec — Recording 2 streams (2.0 MB/s)"
        );

        tray.set_locale(DesktopLocale::ZhCn);
        let translated = tray.take_change().expect("translated snapshot");
        assert!(translated.recording);
        assert_eq!(translated.status, "正在录制：2 个直播流 (2.0 MB/s)");
        assert_eq!(
            translated.tooltip,
            "Rust-Srec — 正在录制 2 个直播流 (2.0 MB/s)"
        );
        assert_eq!(
            translated.menu,
            TrayMenuLabels {
                show_hide: "显示 / 隐藏".to_string(),
                open_recordings: Some("打开录制文件夹".to_string()),
                open_logs: "打开日志文件夹".to_string(),
                open_data: "打开数据文件夹".to_string(),
                check_updates: "检查更新".to_string(),
                quit: "退出".to_string(),
            }
        );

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
        tray.set_activity(summary(1, 0));
        tray.set_shutting_down(1);
        let finalizing = tray.take_change().expect("shutdown snapshot");
        assert_eq!(finalizing.status, "Finalizing recordings...");
        assert_eq!(
            finalizing.tooltip,
            "Rust-Srec — Finalizing recordings before exit..."
        );

        tray.set_activity(summary(1, 4096));
        assert_eq!(tray.take_change(), None);

        tray.set_locale(DesktopLocale::ZhCn);
        let translated = tray.take_change().expect("translated snapshot");
        assert_eq!(translated.status, "正在保存录制…");
    }
}
