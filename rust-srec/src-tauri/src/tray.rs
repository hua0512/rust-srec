use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rust_srec::backend::ActiveRecordingSummary;
use tauri::Emitter;
use tauri::Manager;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri_plugin_opener::OpenerExt;

use crate::desktop_notifications::{APP_DISPLAY_NAME, show_desktop_notification};
use crate::desktop_settings::open_recordings_folder_for_app;
use crate::i18n::{DesktopLocale, t_str_in};
use crate::lifecycle::{DesktopBackendState, exit_owned, request_desktop_quit};
use crate::updates::{
    EVENT_DESKTOP_UPDATE_AVAILABLE, fetch_update_info, update_available_notification_copy,
};
use crate::window_state::{show_main_window, toggle_main_window};

pub const TRAY_ID: &str = "rust-srec-tray";

/// Longest gap between two left clicks on the tray icon that are handled as
/// one double-click. Equals the default Windows double-click time.
const TRAY_DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(500);

pub fn format_speed_bytes_per_sec(bytes_per_sec: u64) -> String {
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

pub fn format_tray_tooltip(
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

pub fn format_tray_status_label(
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

fn blend_rgba(dst: &mut [u8], src: [u8; 4], coverage: f32) {
    let src_a = (f32::from(src[3]) / 255.0) * coverage.clamp(0.0, 1.0);
    if src_a <= 0.0 {
        return;
    }
    let dst_a = f32::from(dst[3]) / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 0.0 {
        return;
    }

    for channel in 0..3 {
        let s = f32::from(src[channel]);
        let d = f32::from(dst[channel]);
        let blended = (s * src_a + d * dst_a * (1.0 - src_a)) / out_a;
        dst[channel] = blended.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Overlay a red recording indicator dot with a crisp white border ring in the
/// bottom-right corner of an RGBA tray icon buffer.
pub fn composite_recording_badge(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let expected_len = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0 || height == 0 || out.len() < expected_len {
        return out;
    }

    const RED: [u8; 4] = [239, 68, 68, 255];
    const RING: [u8; 4] = [255, 255, 255, 240];

    let min_dim = width.min(height) as f32;
    let max_r = (min_dim * 0.45).max(0.5);
    let outer_r = (min_dim * 0.19).clamp(2.5_f32.min(max_r), max_r);
    let inner_r = (outer_r * 0.72).max(1.5_f32.min(outer_r));
    let margin = (min_dim * 0.03).max(0.5);
    let cx = width as f32 - outer_r - margin;
    let cy = height as f32 - outer_r - margin;

    let min_x = (cx - outer_r - 1.0).floor().max(0.0) as u32;
    let max_x = (cx + outer_r + 1.0).ceil().min(width as f32) as u32;
    let min_y = (cy - outer_r - 1.0).floor().max(0.0) as u32;
    let max_y = (cy + outer_r + 1.0).ceil().min(height as f32) as u32;

    for y in min_y..max_y {
        for x in min_x..max_x {
            let dx = (x as f32 + 0.5) - cx;
            let dy = (y as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > outer_r + 0.5 {
                continue;
            }

            let idx = ((y as usize) * (width as usize) + (x as usize)) * 4;
            let pixel = &mut out[idx..idx + 4];

            let ring_cov = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            blend_rgba(pixel, RING, ring_cov);

            if dist < inner_r + 0.5 {
                let red_cov = (inner_r + 0.5 - dist).clamp(0.0, 1.0);
                blend_rgba(pixel, RED, red_cov);
            }
        }
    }

    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayMenuLabels {
    show_hide: String,
    open_recordings: String,
    open_logs: String,
    open_data: String,
    check_updates: String,
    #[cfg(feature = "devtools")]
    devtools: String,
    quit: String,
}

impl TrayMenuLabels {
    fn for_locale(locale: DesktopLocale) -> Self {
        Self {
            show_hide: t_str_in!(locale, "tray.menu.show_hide"),
            open_recordings: t_str_in!(locale, "tray.menu.open_recordings"),
            open_logs: t_str_in!(locale, "tray.menu.open_logs"),
            open_data: t_str_in!(locale, "tray.menu.open_data"),
            check_updates: t_str_in!(locale, "tray.menu.check_updates"),
            #[cfg(feature = "devtools")]
            devtools: t_str_in!(locale, "tray.menu.devtools"),
            quit: t_str_in!(locale, "tray.menu.quit"),
        }
    }
}

struct InitialTrayPresentation {
    menu_labels: TrayMenuLabels,
    tooltip: String,
    status_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayStateDiff {
    status_label: Option<String>,
    menu_labels: Option<TrayMenuLabels>,
    tooltip: Option<String>,
    recording_icon: Option<bool>,
}

/// Pure presentation state for the tray icon and context menu, kept separate
/// from Tauri handles so status/locale coalescing and diffing stay unit-testable.
struct TrayPresentationState {
    remote_host: Option<String>,
    desired_summary: ActiveRecordingSummary,
    desired_locale: DesktopLocale,
    shutting_down: bool,
    applied_recording: bool,
    applied_tooltip: String,
    applied_status_label: String,
    applied_menu_locale: DesktopLocale,
}

impl TrayPresentationState {
    fn new(
        remote_host: Option<String>,
        initial_locale: DesktopLocale,
    ) -> (Self, InitialTrayPresentation) {
        let initial_summary = ActiveRecordingSummary {
            active_count: 0,
            total_speed_bytes_per_sec: 0,
        };
        let rendered = render_tray_status(
            remote_host.as_deref(),
            initial_summary,
            false,
            initial_locale,
        );
        let menu_labels = TrayMenuLabels::for_locale(initial_locale);

        let state = Self {
            remote_host,
            desired_summary: initial_summary,
            desired_locale: initial_locale,
            shutting_down: false,
            applied_recording: rendered.recording,
            applied_tooltip: rendered.tooltip.clone(),
            applied_status_label: rendered.status_label.clone(),
            applied_menu_locale: initial_locale,
        };
        let initial = InitialTrayPresentation {
            menu_labels,
            tooltip: rendered.tooltip,
            status_label: rendered.status_label,
        };

        (state, initial)
    }

    fn has_pending_changes(&self) -> bool {
        if self.desired_locale != self.applied_menu_locale {
            return true;
        }
        let rendered = render_tray_status(
            self.remote_host.as_deref(),
            self.desired_summary,
            self.shutting_down,
            self.desired_locale,
        );
        rendered.recording != self.applied_recording
            || rendered.tooltip != self.applied_tooltip
            || rendered.status_label != self.applied_status_label
    }

    fn set_activity(&mut self, summary: ActiveRecordingSummary, shutting_down: bool) -> bool {
        if self.shutting_down && !shutting_down {
            return false;
        }
        if shutting_down {
            self.shutting_down = true;
        }
        self.desired_summary = summary;
        self.has_pending_changes()
    }

    fn set_locale(&mut self, locale: DesktopLocale) -> bool {
        self.desired_locale = locale;
        self.has_pending_changes()
    }

    fn take_diff(&mut self) -> Option<TrayStateDiff> {
        let rendered = render_tray_status(
            self.remote_host.as_deref(),
            self.desired_summary,
            self.shutting_down,
            self.desired_locale,
        );

        let recording_icon = (rendered.recording != self.applied_recording).then(|| {
            self.applied_recording = rendered.recording;
            rendered.recording
        });

        let tooltip = (rendered.tooltip != self.applied_tooltip).then(|| {
            self.applied_tooltip = rendered.tooltip.clone();
            rendered.tooltip
        });

        let status_label = (rendered.status_label != self.applied_status_label).then(|| {
            self.applied_status_label = rendered.status_label.clone();
            rendered.status_label
        });

        let menu_labels = (self.desired_locale != self.applied_menu_locale).then(|| {
            self.applied_menu_locale = self.desired_locale;
            TrayMenuLabels::for_locale(self.desired_locale)
        });

        if recording_icon.is_none()
            && tooltip.is_none()
            && status_label.is_none()
            && menu_labels.is_none()
        {
            return None;
        }

        Some(TrayStateDiff {
            status_label,
            menu_labels,
            tooltip,
            recording_icon,
        })
    }
}

struct TrayMenuItems {
    status: MenuItem<tauri::Wry>,
    show_hide: MenuItem<tauri::Wry>,
    open_recordings: Option<MenuItem<tauri::Wry>>,
    open_logs: MenuItem<tauri::Wry>,
    open_data: MenuItem<tauri::Wry>,
    check_updates: MenuItem<tauri::Wry>,
    #[cfg(feature = "devtools")]
    devtools: Option<MenuItem<tauri::Wry>>,
    quit: MenuItem<tauri::Wry>,
}

impl TrayMenuItems {
    fn collect_label_updates(
        &self,
        labels: TrayMenuLabels,
        out: &mut Vec<(MenuItem<tauri::Wry>, String)>,
    ) {
        out.push((self.show_hide.clone(), labels.show_hide));
        if let Some(open_recordings) = &self.open_recordings {
            out.push((open_recordings.clone(), labels.open_recordings));
        }
        out.push((self.open_logs.clone(), labels.open_logs));
        out.push((self.open_data.clone(), labels.open_data));
        out.push((self.check_updates.clone(), labels.check_updates));
        #[cfg(feature = "devtools")]
        if let Some(devtools) = &self.devtools {
            out.push((devtools.clone(), labels.devtools));
        }
        out.push((self.quit.clone(), labels.quit));
    }
}

pub(crate) struct TrayController {
    items: TrayMenuItems,
    idle_icon: Image<'static>,
    recording_icon: Image<'static>,
    state: TrayPresentationState,
    dispatch_scheduled: bool,
}

struct PlannedTrayUpdate {
    menu_text_updates: Vec<(MenuItem<tauri::Wry>, String)>,
    tooltip: Option<String>,
    icon: Option<Image<'static>>,
}

impl TrayController {
    fn take_planned_update(&mut self) -> Option<PlannedTrayUpdate> {
        let diff = self.state.take_diff()?;
        let mut menu_text_updates = Vec::new();

        if let Some(status_label) = diff.status_label {
            menu_text_updates.push((self.items.status.clone(), status_label));
        }
        if let Some(labels) = diff.menu_labels {
            self.items
                .collect_label_updates(labels, &mut menu_text_updates);
        }

        let icon = diff.recording_icon.map(|recording| {
            if recording {
                self.recording_icon.clone()
            } else {
                self.idle_icon.clone()
            }
        });

        Some(PlannedTrayUpdate {
            menu_text_updates,
            tooltip: diff.tooltip,
            icon,
        })
    }
}

pub(crate) fn setup_tray(
    app: &tauri::AppHandle,
    remote_host: Option<String>,
    initial_locale: DesktopLocale,
) -> tauri::Result<TrayController> {
    let is_local = remote_host.is_none();
    let (presentation_state, initial) = TrayPresentationState::new(remote_host, initial_locale);
    let initial_labels = &initial.menu_labels;

    let status_item = MenuItem::new(app, &initial.status_label, false, None::<&str>)?;
    let sep_top = PredefinedMenuItem::separator(app)?;
    let show_hide = MenuItem::new(app, &initial_labels.show_hide, true, None::<&str>)?;
    let open_recordings = is_local
        .then(|| MenuItem::new(app, &initial_labels.open_recordings, true, None::<&str>))
        .transpose()?;
    let open_logs = MenuItem::new(app, &initial_labels.open_logs, true, None::<&str>)?;
    let open_data = MenuItem::new(app, &initial_labels.open_data, true, None::<&str>)?;
    let check_updates = MenuItem::new(app, &initial_labels.check_updates, true, None::<&str>)?;
    let sep_bottom = PredefinedMenuItem::separator(app)?;

    #[cfg(feature = "devtools")]
    let devtools = {
        let enabled =
            cfg!(debug_assertions) || std::env::var_os("RUST_SREC_DESKTOP_DEVTOOLS").is_some();
        enabled
            .then(|| MenuItem::new(app, &initial_labels.devtools, true, None::<&str>))
            .transpose()?
    };

    let quit = MenuItem::new(app, &initial_labels.quit, true, None::<&str>)?;

    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        vec![&status_item, &sep_top, &show_hide];

    if let Some(open_recordings_item) = &open_recordings {
        items.push(open_recordings_item);
    }

    items.push(&open_logs);
    items.push(&open_data);
    items.push(&check_updates);
    items.push(&sep_bottom);

    #[cfg(feature = "devtools")]
    if let Some(devtools_item) = &devtools {
        items.push(devtools_item);
    }

    items.push(&quit);

    let menu = Menu::with_items(app, &items)?;

    let show_hide_id = show_hide.id().clone();
    let open_recordings_id = open_recordings.as_ref().map(|item| item.id().clone());
    let open_logs_id = open_logs.id().clone();
    let open_data_id = open_data.id().clone();
    let check_updates_id = check_updates.id().clone();
    #[cfg(feature = "devtools")]
    let devtools_id = devtools.as_ref().map(|item| item.id().clone());
    let quit_id = quit.id().clone();

    let idle_icon = tauri::include_image!("./icons/32x32.png").to_owned();
    let recording_rgba =
        composite_recording_badge(idle_icon.rgba(), idle_icon.width(), idle_icon.height());
    let recording_icon = Image::new_owned(recording_rgba, idle_icon.width(), idle_icon.height());

    let last_left_click = Mutex::new(None::<Instant>);

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(idle_icon.clone())
        .tooltip(&initial.tooltip)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app: &tauri::AppHandle, event| {
            if event.id == quit_id {
                request_desktop_quit(app.clone());
                return;
            }
            #[cfg(feature = "devtools")]
            {
                if devtools_id.as_ref().is_some_and(|id| event.id == *id) {
                    if let Some(window) = app.get_webview_window("main") {
                        if window.is_devtools_open() {
                            window.close_devtools();
                        } else {
                            window.open_devtools();
                        }
                    }
                    return;
                }
            }
            if event.id == show_hide_id {
                toggle_main_window(app);
                return;
            }
            if open_recordings_id
                .as_ref()
                .is_some_and(|id| event.id == *id)
            {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(state) = app_handle.try_state::<DesktopBackendState>() else {
                        return;
                    };
                    if let Err(error) = open_recordings_folder_for_app(&app_handle, &state).await {
                        log::warn!("Failed to open recordings folder from tray: {}", error);
                    }
                });
                return;
            }
            if event.id == open_logs_id {
                if let Some(state) = app.try_state::<DesktopBackendState>() {
                    let path = state.log_dir.to_string_lossy().into_owned();
                    if let Err(error) = app.opener().open_path(path.clone(), None::<&str>) {
                        log::warn!("Failed to open logs folder '{}' from tray: {}", path, error);
                    }
                }
                return;
            }
            if event.id == open_data_id {
                if let Some(state) = app.try_state::<DesktopBackendState>() {
                    let path = state.data_dir.to_string_lossy().into_owned();
                    if let Err(error) = app.opener().open_path(path.clone(), None::<&str>) {
                        log::warn!("Failed to open data folder '{}' from tray: {}", path, error);
                    }
                }
                return;
            }
            if event.id == check_updates_id {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(state) = app_handle.try_state::<DesktopBackendState>() else {
                        return;
                    };
                    match fetch_update_info(&state).await {
                        Ok(info) if info.update_available => {
                            let locale = state.active_locale();
                            if let Err(error) =
                                app_handle.emit(EVENT_DESKTOP_UPDATE_AVAILABLE, &info)
                            {
                                log::warn!(
                                    "Failed to emit desktop update available event: {}",
                                    error
                                );
                            }
                            let main_visible = app_handle
                                .get_webview_window("main")
                                .and_then(|window| window.is_visible().ok())
                                .unwrap_or(false);
                            if main_visible {
                                show_main_window(&app_handle);
                            } else {
                                let (title, body) =
                                    update_available_notification_copy(&info, locale);
                                if let Err(error) =
                                    show_desktop_notification(&app_handle, title, body).await
                                {
                                    log::warn!(
                                        "Failed to show update available notification: {}",
                                        error
                                    );
                                }
                            }
                        }
                        Ok(info) => {
                            let locale = state.active_locale();
                            if let Err(error) = show_desktop_notification(
                                &app_handle,
                                APP_DISPLAY_NAME.to_string(),
                                t_str_in!(
                                    locale,
                                    "notifications.up_to_date_body",
                                    current = info.current_version.as_str()
                                ),
                            )
                            .await
                            {
                                log::warn!("Failed to show up-to-date notification: {}", error);
                            }
                        }
                        Err(error) => {
                            let locale = state.active_locale();
                            log::warn!("Tray update check failed: {}", error);
                            if let Err(notify_error) = show_desktop_notification(
                                &app_handle,
                                t_str_in!(locale, "notifications.update_check_failed_title"),
                                error,
                            )
                            .await
                            {
                                log::warn!(
                                    "Failed to show update error notification: {}",
                                    notify_error
                                );
                            }
                        }
                    }
                });
            }
        })
        .on_tray_icon_event(move |tray: &tauri::tray::TrayIcon, event| {
            // A double-click must leave the window shown, but it does not
            // arrive as one event: Windows reports click, double-click, click,
            // and macOS reports two clicks and no double-click. So a click
            // toggles the window only when no other click came just before it.
            let double_click = match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => false,
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => true,
                _ => return,
            };
            let now = Instant::now();
            let follows_click = last_left_click
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .replace(now)
                .is_some_and(|previous| now.duration_since(previous) < TRAY_DOUBLE_CLICK_WINDOW);
            if double_click || follows_click {
                show_main_window(tray.app_handle());
            } else {
                toggle_main_window(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(TrayController {
        items: TrayMenuItems {
            status: status_item,
            show_hide,
            open_recordings,
            open_logs,
            open_data,
            check_updates,
            #[cfg(feature = "devtools")]
            devtools,
            quit,
        },
        idle_icon,
        recording_icon,
        state: presentation_state,
        dispatch_scheduled: false,
    })
}

fn schedule_tray_flush(app: &tauri::AppHandle) {
    let app_handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        flush_tray_updates(&app_handle);
    }) {
        log::warn!("Failed to dispatch tray update on main thread: {}", error);
        if let Some(state) = app.try_state::<DesktopBackendState>()
            && let Ok(mut guard) = state.tray_controller.lock()
            && let Some(controller) = guard.as_mut()
        {
            controller.dispatch_scheduled = false;
        }
    }
}

fn flush_tray_updates(app: &tauri::AppHandle) {
    let planned = {
        let Some(state) = app.try_state::<DesktopBackendState>() else {
            return;
        };
        let Ok(mut guard) = state.tray_controller.lock() else {
            return;
        };
        let Some(controller) = guard.as_mut() else {
            return;
        };
        controller.dispatch_scheduled = false;

        if !controller.state.shutting_down && exit_owned(app) {
            return;
        }

        controller.take_planned_update()
    };

    let Some(update) = planned else {
        return;
    };

    for (item, label) in update.menu_text_updates {
        if let Err(error) = item.set_text(label) {
            log::warn!("Failed to update tray menu item: {}", error);
        }
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Some(tooltip) = update.tooltip
            && let Err(error) = tray.set_tooltip(Some(tooltip))
        {
            log::warn!("Failed to update tray tooltip: {}", error);
        }
        if let Some(icon) = update.icon
            && let Err(error) = tray.set_icon(Some(icon))
        {
            log::warn!("Failed to update tray icon: {}", error);
        }
    }
}

fn mutate_tray(app: &tauri::AppHandle, mutate: impl FnOnce(&mut TrayPresentationState) -> bool) {
    let should_dispatch = {
        let Some(state) = app.try_state::<DesktopBackendState>() else {
            return;
        };
        let Ok(mut guard) = state.tray_controller.lock() else {
            return;
        };
        let Some(controller) = guard.as_mut() else {
            return;
        };
        if mutate(&mut controller.state) && !controller.dispatch_scheduled {
            controller.dispatch_scheduled = true;
            true
        } else {
            false
        }
    };

    if should_dispatch {
        schedule_tray_flush(app);
    }
}

/// Apply changed tray status, tooltip, and icon badge asynchronously on the
/// main event loop so callers on background tasks never block on a main thread
/// parked in `RunEvent::Exit`.
pub(crate) fn update_tray(
    app: &tauri::AppHandle,
    summary: ActiveRecordingSummary,
    shutting_down: bool,
) {
    if !shutting_down && exit_owned(app) {
        return;
    }
    mutate_tray(app, |state| state.set_activity(summary, shutting_down));
}

/// Relocalize all tray menu items, status text, and tooltip on the main event
/// loop. Mutating existing items in place is required on Linux where a tray's
/// menu cannot be swapped out after creation.
pub(crate) fn update_tray_locale(app: &tauri::AppHandle, locale: DesktopLocale) {
    if exit_owned(app) {
        return;
    }
    mutate_tray(app, |state| state.set_locale(locale));
}

/// Identifier of the application menu's Quit item.
pub(crate) const APP_MENU_QUIT_ID: &str = "app-menu-quit";

/// Tauri's default macOS menu with Quit routed through this app.
///
/// The predefined Quit item sends AppKit `terminate:`, which never raises
/// `ExitRequested`, so Cmd-Q and the application menu would skip the backend
/// drain that the tray's Quit performs. A regular item with the same key
/// equivalent goes through `AppHandle::exit` instead. Everything else mirrors
/// `Menu::default` so the Edit key equivalents keep reaching the webview and
/// the Window and Help submenus keep their AppKit roles.
pub(crate) fn app_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    use tauri::menu::{
        AboutMetadata, HELP_SUBMENU_ID, PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID,
    };

    let package = app.package_info();
    let bundle = &app.config().bundle;
    let about = AboutMetadata {
        name: Some(package.name.clone()),
        version: Some(package.version.to_string()),
        copyright: bundle.copyright.clone(),
        authors: bundle.publisher.clone().map(|publisher| vec![publisher]),
        ..Default::default()
    };
    let quit = MenuItem::with_id(
        app,
        APP_MENU_QUIT_ID,
        format!("Quit {}", package.name),
        true,
        Some("CmdOrCtrl+Q"),
    )?;

    let application = Submenu::with_items(
        app,
        package.name.clone(),
        true,
        &[
            &PredefinedMenuItem::about(app, None, Some(about))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    let file = Submenu::with_items(
        app,
        "File",
        true,
        &[&PredefinedMenuItem::close_window(app, None)?],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        "View",
        true,
        &[&PredefinedMenuItem::fullscreen(app, None)?],
    )?;
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;
    let help = Submenu::with_id_and_items(app, HELP_SUBMENU_ID, "Help", true, &[])?;

    Menu::with_items(app, &[&application, &file, &edit, &view, &window, &help])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_recording_badge_blends_over_transparent_pixels_and_handles_edge_sizes() {
        // Transparent 32x32 buffer exercises alpha blending when `dst_a == 0`.
        let width = 32_u32;
        let height = 32_u32;
        let transparent = vec![0_u8; (width * height * 4) as usize];
        let badged = composite_recording_badge(&transparent, width, height);
        assert_eq!(badged.len(), transparent.len());

        // Top-left quadrant remains untouched.
        for y in 0..16_usize {
            for x in 0..16_usize {
                let idx = (y * width as usize + x) * 4;
                assert_eq!(&badged[idx..idx + 4], &[0, 0, 0, 0]);
            }
        }

        // Bottom-right quadrant contains composited opaque red badge pixels.
        let has_red_badge_pixel = (16..32_usize).any(|y| {
            (16..32_usize).any(|x| {
                let idx = (y * width as usize + x) * 4;
                badged[idx] > 200
                    && badged[idx + 1] < 100
                    && badged[idx + 2] < 100
                    && badged[idx + 3] == 255
            })
        });
        assert!(has_red_badge_pixel, "expected red badge in bottom-right");

        // Tiny icons (where min_dim <= 5) must not panic on radius clamping.
        let tiny = vec![0_u8; 4 * 4 * 4];
        assert_eq!(composite_recording_badge(&tiny, 4, 4).len(), tiny.len());

        // Zero-dimension and truncated buffers return safely without panicking.
        assert!(composite_recording_badge(&[], 0, 0).is_empty());
        let truncated = vec![1_u8; 10];
        assert_eq!(composite_recording_badge(&truncated, 8, 8), truncated);
    }

    #[test]
    fn tray_presentation_updates_all_labels_when_locale_switches_mid_recording() {
        let (mut state, initial) = TrayPresentationState::new(None, DesktopLocale::En);
        assert_eq!(initial.menu_labels.quit, "Quit");
        assert_eq!(initial.tooltip, "Rust-Srec — Idle");
        assert_eq!(initial.status_label, "Idle — No active recordings");

        let recording = ActiveRecordingSummary {
            active_count: 2,
            total_speed_bytes_per_sec: 2 * 1024 * 1024,
        };
        assert!(state.set_activity(recording, false));
        let diff = state.take_diff().expect("recording update diff");
        assert_eq!(diff.recording_icon, Some(true));
        assert_eq!(diff.menu_labels, None);
        assert_eq!(
            diff.status_label.as_deref(),
            Some("Recording: 2 streams (2.0 MB/s)")
        );
        assert_eq!(
            diff.tooltip.as_deref(),
            Some("Rust-Srec — Recording 2 streams (2.0 MB/s)")
        );

        // Switching language while recording relocalizes status, tooltip, and
        // menu items together without toggling the recording badge icon.
        assert!(state.set_locale(DesktopLocale::ZhCn));
        let diff = state.take_diff().expect("locale switch diff");
        assert_eq!(diff.recording_icon, None);
        assert_eq!(
            diff.status_label.as_deref(),
            Some("正在录制：2 个直播流 (2.0 MB/s)")
        );
        assert_eq!(
            diff.tooltip.as_deref(),
            Some("Rust-Srec — 正在录制 2 个直播流 (2.0 MB/s)")
        );
        let labels = diff.menu_labels.expect("menu labels updated for zh-CN");
        assert_eq!(labels.show_hide, "显示 / 隐藏");
        assert_eq!(labels.open_recordings, "打开录制文件夹");
        assert_eq!(labels.open_logs, "打开日志文件夹");
        assert_eq!(labels.open_data, "打开数据文件夹");
        assert_eq!(labels.check_updates, "检查更新");
        assert_eq!(labels.quit, "退出");

        // Switching away and back before flushing coalesces to a no-op.
        assert!(state.set_locale(DesktopLocale::En));
        assert!(!state.set_locale(DesktopLocale::ZhCn));
        assert_eq!(state.take_diff(), None);
    }

    #[test]
    fn tray_presentation_handles_remote_mode_and_shutdown_latch_across_locales() {
        let (mut remote, initial) = TrayPresentationState::new(
            Some("srec.example.com:12555".to_string()),
            DesktopLocale::En,
        );
        assert_eq!(
            initial.tooltip,
            "Rust-Srec — Remote (srec.example.com:12555)"
        );
        assert_eq!(initial.status_label, "Remote: srec.example.com:12555");

        assert!(remote.set_locale(DesktopLocale::ZhCn));
        let diff = remote.take_diff().expect("remote zh-CN diff");
        assert_eq!(diff.recording_icon, None);
        assert_eq!(
            diff.tooltip.as_deref(),
            Some("Rust-Srec — 远程 (srec.example.com:12555)")
        );
        assert_eq!(
            diff.status_label.as_deref(),
            Some("远程：srec.example.com:12555")
        );

        let (mut local, _) = TrayPresentationState::new(None, DesktopLocale::En);
        let active = ActiveRecordingSummary {
            active_count: 1,
            total_speed_bytes_per_sec: 0,
        };
        assert!(local.set_activity(active, true));
        let diff = local.take_diff().expect("shutdown diff");
        assert_eq!(
            diff.status_label.as_deref(),
            Some("Finalizing recordings...")
        );
        assert_eq!(
            diff.tooltip.as_deref(),
            Some("Rust-Srec — Finalizing recordings before exit...")
        );

        // Late non-shutdown progress events cannot clear the shutdown state.
        assert!(!local.set_activity(active, false));
        assert_eq!(local.take_diff(), None);

        // A locale change during shutdown still translates the shutdown labels.
        assert!(local.set_locale(DesktopLocale::ZhCn));
        let diff = local.take_diff().expect("shutdown locale diff");
        assert_eq!(diff.status_label.as_deref(), Some("正在保存录制…"));
        assert_eq!(
            diff.tooltip.as_deref(),
            Some("Rust-Srec — 正在保存录制，即将退出…")
        );
    }
}
