// Messages of the backend process, one JSON object per line. The Rust side is
// `rust-srec/desktop-host/src/protocol.rs`.

import type {
  ActiveRecording,
  BootFailurePayload,
  BootProgress,
  BootStage,
  DesktopBackendMode,
} from '@bridge';

export interface HostSettings {
  closeToTray: boolean;
  /** Whether the user has said what the close button does. */
  closeChoiceMade: boolean;
  minimizeToTray: boolean;
  /** Whether a window that stays in the tray gives its memory back. */
  hibernateInTray: boolean;
  setupDone: boolean;
}

export interface Listening {
  /** `null` when no port could be opened; `boot-failed` then follows. */
  url: string | null;
  mode: DesktopBackendMode;
  remoteUrl: string | null;
  appVersion: string;
  /** The version that ran before, when it was another one. */
  previousVersion: string | null;
  /** The language chosen in the settings, if any. */
  savedLocale: string | null;
  /** The language of the texts the backend process sends. */
  locale: string;
  settings: HostSettings;
  notifications: unknown;
}

export interface TraySnapshot {
  recording: boolean;
  tooltip: string;
  status: string;
  streamers: ActiveRecording[];
  menu: {
    showHide: string;
    /** `null` when recordings are on another machine. */
    openRecordings: string | null;
    openLogs: string;
    openData: string;
    checkUpdates: string;
    quit: string;
  };
}

export interface HostNotification {
  title: string;
  body: string;
  streamerId: string | null;
  sessionId: string | null;
}

export interface UpdateNotice {
  /** The release, when there is a newer one. */
  info: unknown;
  /** What to show when the page does not: there is none, or the window is hidden. */
  notification: HostNotification | null;
}

/** The question before running recordings are stopped. */
export interface ExitPrompt {
  title: string;
  message: string;
  confirm: string;
  cancel: string;
}

export type HostEvent =
  | { event: 'listening'; payload: Listening }
  | {
      event: 'boot';
      payload: { stage: BootStage; progress: BootProgress | null };
    }
  | { event: 'ready' }
  | { event: 'boot-failed'; payload: BootFailurePayload }
  | { event: 'tray'; payload: TraySnapshot }
  /** Whether the desktop shows tray icons. Only sent on Linux. */
  | { event: 'tray-area'; payload: { shown: boolean } }
  | { event: 'notify'; payload: HostNotification }
  | {
      event: 'drain';
      payload: { activeRecordings: number; streamers: ActiveRecording[] };
    }
  | { event: 'settings-updated'; payload: HostSettings }
  | { event: 'notifications-updated'; payload: unknown }
  | { event: 'update-available'; payload: UpdateNotice }
  | { event: 'license-link' }
  | { event: 'fatal'; payload: { message: string } };

type HostReply = { id: number; ok: unknown } | { id: number; error: string };

export type HostMessage = HostEvent | HostReply;

/** Reads one line, or returns `null` for one that is not a message. */
export function parseHostMessage(line: string): HostMessage | null {
  let message: unknown;
  try {
    message = JSON.parse(line);
  } catch {
    return null;
  }
  if (typeof message !== 'object' || message === null) return null;
  // Both ends ship in one package, so the payloads are not checked again.
  return 'event' in message || 'id' in message
    ? (message as HostMessage)
    : null;
}
