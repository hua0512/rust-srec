import { z } from 'zod';

import type { Locale } from '@/integrations/lingui/i18n';

import { invokeDesktop, isDesktopRuntime, onDesktopEvent } from './bridge';
import type { DesktopBackendMode, DesktopCommand } from './bridge-types';

const DesktopBackendModeSchema = z.enum([
  'local',
  'remote',
]) satisfies z.ZodType<DesktopBackendMode>;

export const DesktopSettingsSchema = z.object({
  closeToTray: z.boolean(),
  minimizeToTray: z.boolean(),
  hibernateInTray: z.boolean(),
  preventSleepWhileRecording: z.boolean(),
  confirmExitWhileRecording: z.boolean(),
  requireLogin: z.boolean(),
  checkUpdatesOnStartup: z.boolean(),
  skippedUpdateVersion: z.string().nullable(),
  backendMode: DesktopBackendModeSchema,
  remoteUrl: z.string().nullable(),
});

export type DesktopSettings = z.infer<typeof DesktopSettingsSchema>;

/** What signing in to the computer does. */
const LoginStartSchema = z.enum(['nothing', 'tray', 'window']);

export type LoginStart = z.infer<typeof LoginStartSchema>;

const DesktopUpdateInfoSchema = z.object({
  currentVersion: z.string(),
  latestVersion: z.string(),
  updateAvailable: z.boolean(),
  releaseUrl: z.string(),
  publishedAt: z.string().nullable(),
  notesExcerpt: z.string().nullable(),
  buildDate: z.number().int().nullable().optional(),
  coveredByLicense: z.boolean().nullable().optional(),
});

export type DesktopUpdateInfo = z.infer<typeof DesktopUpdateInfoSchema>;

const DesktopSettingsSnapshotSchema = DesktopSettingsSchema.extend({
  loginStart: LoginStartSchema,
  dataDir: z.string(),
  logDir: z.string(),
  outputDir: z.string().nullable(),
  activeBackendMode: DesktopBackendModeSchema,
  appVersion: z.string(),
  /** The local account still has its initial password. */
  passwordSetupRequired: z.boolean(),
  /** The account the app signs in as automatically; null in remote mode. */
  localUsername: z.string().nullable(),
  /** The last successful check since the app started, by whomever. */
  updateCheck: z
    .object({ checkedAt: z.number(), info: DesktopUpdateInfoSchema })
    .nullable(),
});

export type DesktopSettingsSnapshot = z.infer<
  typeof DesktopSettingsSnapshotSchema
>;

const DesktopToolStatusSchema = z.object({
  id: z.string(),
  name: z.string(),
  configuredPath: z.string(),
  status: z.enum(['available', 'outdated', 'missing', 'error']),
  version: z.string().nullable(),
  detail: z.string().nullable(),
});

export type DesktopToolStatus = z.infer<typeof DesktopToolStatusSchema>;

/**
 * The number in a version such as `n9.1` or `7.1-full_build-www.gyan.dev`.
 * Versions of builds between releases have none and stay as they are.
 */
export function shortToolVersion({
  version,
}: DesktopToolStatus): string | null {
  return version && (/^[nv]?(\d+(?:\.\d+)+)/.exec(version)?.[1] ?? version);
}

/** The path from the settings at which a tool was not found, if any. */
export function missingToolPath({
  id,
  status,
  configuredPath,
}: DesktopToolStatus): string | null {
  return status === 'missing' && configuredPath !== id ? configuredPath : null;
}

const FolderUsageSchema = z.object({
  path: z.string(),
  /** `null` when counting the files took too long. */
  bytes: z.number().nullable(),
});

const DiskUsageSchema = z.object({
  totalBytes: z.number(),
  freeBytes: z.number(),
  /** `null` when the recordings are on another disk or on a server. */
  recordings: FolderUsageSchema.nullable(),
  /** The database and the logs; `null` when they are on another disk. */
  appData: FolderUsageSchema.nullable(),
});

export type DiskUsage = z.infer<typeof DiskUsageSchema>;

const RemoteConnectionCheckSchema = z.object({
  normalizedUrl: z.string(),
  healthy: z.boolean(),
  statusCode: z.number(),
  detail: z.string().nullable(),
});

export type RemoteConnectionCheck = z.infer<typeof RemoteConnectionCheckSchema>;

type DesktopSystemFolderLocation = 'data' | 'logs';

/** Runs a command of the desktop shell and checks its reply. */
async function callDesktop<T>(
  command: DesktopCommand,
  args: Record<string, unknown> | undefined,
  schema: z.ZodType<T>,
): Promise<T> {
  return schema.parse(await invokeDesktop(command, args));
}

const NoReplySchema = z.unknown().transform((): void => undefined);

export function getDesktopSettings(): Promise<DesktopSettingsSnapshot> {
  return callDesktop(
    'get_desktop_settings',
    undefined,
    DesktopSettingsSnapshotSchema,
  );
}

export async function updateDesktopSettings(
  settings: DesktopSettings,
): Promise<DesktopSettings> {
  return callDesktop(
    'update_desktop_settings',
    { settings: DesktopSettingsSchema.parse(settings) },
    DesktopSettingsSchema,
  );
}

/**
 * Replaces the local account's initial password. The shell refuses once the
 * account has a password of its own. Setting it signs out every session of
 * that account, this one included.
 */
export function setDesktopPassword(password: string): Promise<void> {
  return callDesktop('set_desktop_password', { password }, NoReplySchema);
}

export function setLoginStart(start: LoginStart): Promise<LoginStart> {
  return callDesktop('set_login_start', { start }, LoginStartSchema);
}

/** Creates the recordings folder and ends the first-run page for good. */
export function finishDesktopSetup(): Promise<void> {
  return callDesktop('finish_setup', undefined, NoReplySchema);
}

/** Records into `path` from now on. */
export function setRecordingsFolder(path: string): Promise<string> {
  return callDesktop('set_recordings_folder', { path }, z.string());
}

/**
 * How full a disk is. Counting the files may take some seconds. `null` when
 * the system does not know the disk, as with some network folders.
 */
export function getDiskUsage(
  of: 'recordings' | 'app_data',
): Promise<DiskUsage | null> {
  return callDesktop('disk_usage', { of }, DiskUsageSchema.nullable());
}

/** Answers `close-requested`; `null` keeps the window open. */
export function answerCloseRequest(keep: boolean | null): Promise<void> {
  return callDesktop('answer_close_request', { keep }, NoReplySchema);
}

/**
 * Syncs the active frontend locale to the desktop shell so native surfaces
 * (system tray menu, tooltips, confirmation dialogs, and OS notifications)
 * stay in the same language. Best-effort: failures are logged and swallowed
 * so changing the UI language is never blocked.
 */
export async function syncDesktopLocale(
  locale: Locale,
  options?: { persist?: boolean },
): Promise<void> {
  if (!isDesktopRuntime()) return;
  try {
    await callDesktop(
      'set_desktop_locale',
      { locale, persist: options?.persist ?? true },
      NoReplySchema,
    );
  } catch (error) {
    console.warn('[desktop] failed to sync desktop locale:', error);
  }
}

export function openDesktopRecordingsFolder(): Promise<void> {
  return callDesktop('open_recordings_folder', undefined, NoReplySchema);
}

export function openDesktopSystemFolder(
  location: DesktopSystemFolderLocation,
): Promise<void> {
  return callDesktop(
    'open_desktop_recovery_location',
    { location },
    NoReplySchema,
  );
}

export function checkDesktopTools(): Promise<DesktopToolStatus[]> {
  return callDesktop(
    'check_desktop_tools',
    undefined,
    z.array(DesktopToolStatusSchema),
  );
}

export function checkForDesktopUpdates(): Promise<DesktopUpdateInfo> {
  return callDesktop('check_for_updates', undefined, DesktopUpdateInfoSchema);
}

export function skipDesktopUpdateVersion(
  version: string | null,
): Promise<DesktopSettings> {
  return callDesktop('skip_update_version', { version }, DesktopSettingsSchema);
}

export function testRemoteBackendConnection(
  url: string,
): Promise<RemoteConnectionCheck> {
  return callDesktop(
    'test_remote_backend_connection',
    { url },
    RemoteConnectionCheckSchema,
  );
}

export function restartDesktopApp(): Promise<void> {
  return callDesktop('restart_desktop', undefined, NoReplySchema);
}

export async function openDesktopExternalUrl(url: string): Promise<void> {
  await invokeDesktop('open_external', { url });
}

export function onDesktopSettingsUpdated(
  onUpdate: (settings: DesktopSettings) => void,
): () => void {
  return onDesktopEvent('settings-updated', (payload) => {
    const parsed = DesktopSettingsSchema.safeParse(payload);
    if (parsed.success) onUpdate(parsed.data);
  });
}

export function onDesktopUpdateAvailable(
  onUpdate: (info: DesktopUpdateInfo) => void,
): () => void {
  return onDesktopEvent('update-available', (payload) => {
    const parsed = DesktopUpdateInfoSchema.safeParse(payload);
    if (parsed.success) onUpdate(parsed.data);
  });
}
