import { invokeDesktop } from '@/desktop/bridge';

const WINDOWS_DRIVE_PREFIX = /^[a-zA-Z]:[/\\]/;

export interface PickDesktopPathOptions {
  mode: 'directory' | 'file';
  defaultPath?: string;
}

/**
 * Returns a trimmed path only when `value` looks like an actual filesystem path,
 * filtering out empty strings, unexpanded `~` shortcuts, and bare binary names
 * such as `'ffmpeg'` or `'streamlink'`.
 */
function resolveDialogDefaultPath(
  value: string | undefined,
): string | undefined {
  const trimmed = value?.trim();
  if (!trimmed || trimmed.startsWith('~')) return undefined;
  if (
    trimmed.includes('/') ||
    trimmed.includes('\\') ||
    WINDOWS_DRIVE_PREFIX.test(trimmed)
  ) {
    return trimmed;
  }
  return undefined;
}

/** Lets the user choose a folder or a file. Resolves to `null` if they do not. */
export async function pickDesktopPath(
  options: PickDesktopPathOptions,
): Promise<string | null> {
  const selected = await invokeDesktop('pick_path', {
    mode: options.mode,
    defaultPath: resolveDialogDefaultPath(options.defaultPath),
  });
  return typeof selected === 'string' ? selected : null;
}

/** Opens an existing folder in the file manager. */
export async function openDesktopDirectory(path: string): Promise<void> {
  await invokeDesktop('open_directory_in_explorer', { path });
}

/** Selects `path` in the file manager. */
export async function revealItemInDir(path: string): Promise<void> {
  await invokeDesktop('reveal_item', { path });
}

/** Opens a recorded output in the system's default media player. */
export async function openRecordingInPlayer(outputId: string): Promise<void> {
  await invokeDesktop('open_recording_in_player', { outputId });
}

/**
 * Opens an output file of a direct download, named by the download's ID and
 * the file's position in it, in the system's default media player.
 */
export async function openDirectDownloadInPlayer(
  downloadId: string,
  fileIndex: number,
): Promise<void> {
  await invokeDesktop('open_direct_download_in_player', {
    downloadId,
    fileIndex,
  });
}
