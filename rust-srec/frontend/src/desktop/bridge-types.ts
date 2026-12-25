// The contract between this page and the desktop shell. The shell in
// `rust-srec/desktop` imports it, so keep it free of imports and of code.

export type DesktopBackendMode = 'local' | 'remote';

/** Parts of the backend's start, in order. */
export type BootStage =
  | 'logging'
  | 'database'
  | 'migrations'
  | 'backend'
  | 'services'
  | 'api_server';

/** Which update of the database is running, starting at 1. */
export interface BootProgress {
  step: number;
  steps: number;
}

export type BootFailureKind =
  | 'database_busy'
  | 'permission_denied'
  | 'storage_full'
  | 'database_corrupt'
  | 'migration_failed'
  | 'logging_failed'
  | 'service_failed'
  | 'api_server_failed'
  | 'unknown';

export interface BootFailurePayload {
  stage: BootStage;
  kind: BootFailureKind;
  /** The error as the backend reported it, in English. */
  details: string;
}

/** What is recorded of one streamer. */
export interface ActiveRecording {
  id: string;
  name: string;
  avatarUrl: string | null;
  /** In milliseconds. */
  startedAt: number;
  sizeBytes: number;
}

/** What a click on a notification or in the tray menu asks to see. */
export interface OpenTarget {
  streamerId: string | null;
  sessionId: string | null;
}

/** What the backend process is doing. */
export type BackendState =
  | {
      phase: 'starting';
      stage: BootStage | null;
      /** Set while an existing database is updated. */
      progress: BootProgress | null;
    }
  | { phase: 'ready' }
  /** It could not start. Trying again is up to the user. */
  | { phase: 'failed'; failure: BootFailurePayload }
  /** It ended by itself and is started again. */
  | { phase: 'restarting'; attempt: number }
  /** It kept ending by itself. Nothing records any more. */
  | {
      phase: 'stopped';
      since: number;
      details: string;
      /** What it recorded until then. */
      recordings: ActiveRecording[];
    }
  /** The app or, to start again, only the backend is being closed. */
  | {
      phase: 'closing';
      restarting: boolean;
      recordings: ClosingRecording[];
    };

export interface ClosingRecording extends ActiveRecording {
  saved: boolean;
}

/** What the page needs before it can load anything. */
export interface DesktopInitialState {
  /** Address of the backend in use, without a trailing slash or `/api`. */
  backendUrl: string | null;
  backendMode: DesktopBackendMode;
  remoteUrl: string | null;
  locale: string | null;
  notifications: unknown;
  appVersion: string;
  /** The version that ran before, when it was another one. */
  previousVersion: string | null;
  /** Whether the first-run page is done with. */
  setupDone: boolean;
  backend: BackendState;
}

/** Commands the backend process answers. */
export type HostCommand =
  | 'get_desktop_settings'
  | 'update_desktop_settings'
  | 'set_desktop_locale'
  /** `{ start: LoginStart }`, answered with the one in effect. */
  | 'set_login_start'
  /** Creates the recordings folder and does not show the first-run page again. */
  | 'finish_setup'
  /** `{ path: string }`, answered with the new output folder setting. */
  | 'set_recordings_folder'
  /** `{ of: 'recordings' | 'app_data' }`, answered with `DiskUsage | null`. */
  | 'disk_usage'
  | 'test_remote_backend_connection'
  | 'desktop_auto_login'
  | 'set_desktop_password'
  | 'check_desktop_tools'
  | 'check_for_updates'
  | 'skip_update_version'
  | 'set_desktop_notifications'
  | 'peek_pending_license_deep_link'
  | 'clear_pending_license_deep_link';

/** Commands for which the backend process checks a path that the shell opens. */
export type OpenCommand =
  | 'open_directory_in_explorer'
  | 'open_recordings_folder'
  | 'open_recording_in_player'
  | 'open_direct_download_in_player';

/** Commands the shell carries out. */
export type ShellCommand =
  /** The first page is on screen, so the window can be shown. */
  | 'frontend_ready'
  /** Asks first when something records, and starts the backend again. */
  | 'restart_desktop'
  | 'quit_desktop'
  /** `{ keep: boolean | null }`, the answer to `close-requested`. */
  | 'answer_close_request'
  /** `{ id: number, idle: boolean }`, the answer to `release-requested`. */
  | 'answer_release_request'
  | 'switch_to_local_backend'
  | 'test_desktop_notifications'
  /** Returns the waiting `OpenTarget`, if any, and forgets it. */
  | 'take_open_target'
  /** `{ location: 'data' | 'logs' }` */
  | 'open_desktop_recovery_location'
  /** `{ mode: 'directory' | 'file', defaultPath?: string }` */
  | 'pick_path'
  /** `{ path: string }` */
  | 'reveal_item'
  /** `{ url: string }`, `http` and `https` only. */
  | 'open_external';

export type DesktopCommand = HostCommand | OpenCommand | ShellCommand;

export type DesktopEvent =
  /** `BackendState` */
  | 'backend-state'
  | 'settings-updated'
  | 'notifications-updated'
  | 'update-available'
  /** A license link is waiting; it carries no token. */
  | 'license-link'
  /** Progress of a file the page saves. */
  | 'file-save'
  /** An `OpenTarget` is waiting. */
  | 'open-target'
  /** `CloseRequest`: ask what the close button does from now on. */
  | 'close-requested'
  /** `ReleaseRequest`: whether the hidden page can be ended to free memory. */
  | 'release-requested';

export interface CloseRequest {
  activeRecordings: number;
  /** Without a tray, an app that is kept open minimizes its window. */
  tray: boolean;
}

export interface ReleaseRequest {
  /** Names the question in its answer. */
  id: number;
}

/** `window.rustSrecDesktop` */
export interface DesktopBridge {
  readonly initial: DesktopInitialState;
  /** The latest state, also when it changed before the page subscribed. */
  backendState(): BackendState;
  invoke(
    command: DesktopCommand,
    args?: Record<string, unknown>,
  ): Promise<unknown>;
  /** Returns the function that ends the subscription. */
  on(event: DesktopEvent, handler: (payload: unknown) => void): () => void;
}
