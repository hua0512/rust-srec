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

export interface BootFailurePayload {
  stage: string;
  kind: string;
  title: string;
  message: string;
  details: string;
}

/** What a click on a notification or in the tray menu asks to see. */
export interface OpenTarget {
  streamerId: string | null;
  sessionId: string | null;
}

/** What the backend process is doing. */
export type BackendState =
  | { phase: 'starting'; stage: BootStage | null }
  | { phase: 'ready' }
  /** It could not start. Trying again is up to the user. */
  | { phase: 'failed'; failure: BootFailurePayload }
  /** It ended by itself and is started again. */
  | { phase: 'restarting'; attempt: number }
  /** It kept ending by itself. Nothing records any more. */
  | { phase: 'stopped'; since: number; details: string }
  /** The app or the backend is being closed. */
  | { phase: 'closing'; activeRecordings: number };

/** What the page needs before it can load anything. */
export interface DesktopInitialState {
  /** Address of the backend in use, without a trailing slash or `/api`. */
  backendUrl: string | null;
  backendMode: DesktopBackendMode;
  remoteUrl: string | null;
  locale: string | null;
  notifications: unknown;
  backend: BackendState;
}

/** Commands the backend process answers. */
export type HostCommand =
  | 'get_desktop_settings'
  | 'update_desktop_settings'
  | 'set_desktop_locale'
  | 'set_autostart_enabled'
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
  | 'open-target';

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
