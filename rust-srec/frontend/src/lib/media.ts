export type PlayerMediaType =
  | 'hls'
  | 'dash'
  | 'flv'
  | 'mpegts'
  | 'mp4'
  | 'mkv'
  | 'audio'
  | 'native'
  | 'auto';

const PLAYABLE_EXTENSIONS = new Set([
  'mp4',
  'webm',
  'ogg',
  'mp3',
  'wav',
  'mkv',
  'flv',
  'ts',
  'm3u8',
]);

// Matches `PLAYABLE_MEDIA_EXTENSIONS` in `desktop-host/src/desktop_media.rs`.
const EXTERNAL_PLAYABLE_EXTENSIONS = new Set([
  'mp4',
  'mkv',
  'flv',
  'ts',
  'm2ts',
  'webm',
  'mov',
  'm4v',
  'mp3',
  'wav',
  'ogg',
  'aac',
  'm4a',
  'flac',
  'm3u8',
]);

const MEDIA_TYPE_ALIASES: Readonly<Record<string, PlayerMediaType>> = {
  hls: 'hls',
  m3u8: 'hls',
  // No in-browser DASH player: these go to the unsupported-format message,
  // not to native playback.
  dash: 'dash',
  mpd: 'dash',
  flv: 'flv',
  'http-flv': 'flv',
  ts: 'mpegts',
  m2ts: 'mpegts',
  mpegts: 'mpegts',
  'mpeg-ts': 'mpegts',
  mp4: 'mp4',
  fmp4: 'mp4',
  m4v: 'mp4',
  mov: 'mp4',
  mkv: 'mkv',
  matroska: 'mkv',
  mp3: 'audio',
  wav: 'audio',
  ogg: 'audio',
  aac: 'audio',
  m4a: 'audio',
  flac: 'audio',
  webm: 'native',
  auto: 'auto',
};

/** Not for URLs: `#` and `?` are ordinary characters in a file name. */
function getFileExtension(path: string): string | undefined {
  const fileName = path.replaceAll('\\', '/').split('/').pop();
  if (!fileName) return undefined;

  const extensionIndex = fileName.lastIndexOf('.');
  if (extensionIndex <= 0 || extensionIndex === fileName.length - 1) {
    return undefined;
  }

  return fileName.slice(extensionIndex + 1).toLowerCase();
}

function getUrlExtension(url: string): string | undefined {
  return getFileExtension(url.split(/[?#]/, 1)[0] ?? '');
}

export function normalizePlayerMediaType(
  value: string | null | undefined,
): PlayerMediaType | undefined {
  if (!value) return undefined;
  return MEDIA_TYPE_ALIASES[value.trim().toLowerCase().replace(/^\./, '')];
}

/** The player type of a recorded or downloaded file, from its path or name. */
export function playerMediaTypeForFile(path: string): PlayerMediaType {
  return normalizePlayerMediaType(getFileExtension(path)) ?? 'auto';
}

/** Sources are read as URLs; use `playerMediaTypeForFile` for a file path. */
export function resolvePlayerMediaType(
  explicitType: string | null | undefined,
  ...sources: Array<string | null | undefined>
): PlayerMediaType {
  const normalizedType = normalizePlayerMediaType(explicitType);
  if (normalizedType) return normalizedType;

  for (const source of sources) {
    if (!source) continue;
    const extension = getUrlExtension(source);
    const detectedType = normalizePlayerMediaType(extension);
    if (detectedType) return detectedType;
  }

  return 'auto';
}

export function isPlayable(output: {
  format: string;
  file_path: string;
}): boolean {
  // Filter out thumbnails and danmu files
  if (output.format === 'THUMBNAIL' || output.format === 'DANMU_XML')
    return false;

  // Whitelist supported extensions
  const extension = getFileExtension(output.file_path);

  return extension !== undefined && PLAYABLE_EXTENSIONS.has(extension);
}

/**
 * Whether the desktop backend's `open_recording_in_player` command accepts this
 * output for launching in the OS default media player.
 */
export function isExternallyPlayable(output: {
  format: string;
  file_path: string;
}): boolean {
  const format = output.format.toUpperCase();
  if (format !== 'VIDEO' && format !== 'AUDIO') {
    return false;
  }
  const extension = getFileExtension(output.file_path);
  return extension !== undefined && EXTERNAL_PLAYABLE_EXTENSIONS.has(extension);
}

interface OutputPath {
  format: string;
  file_path: string;
}

/** The path without its extension, using `/` separators. */
function pathStem(path: string): string {
  const normalized = path.replaceAll('\\', '/');
  const dot = normalized.lastIndexOf('.');
  return dot > normalized.lastIndexOf('/') + 1
    ? normalized.slice(0, dot)
    : normalized;
}

function baseName(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

/**
 * The danmu XML recorded alongside `video`. Recording writes it beside the
 * segment under the same name, so the path minus its extension matches. When a
 * later step moved one of the two, a single XML with the same file name is
 * still accepted; several would be ambiguous.
 */
export function findDanmuOutput<T extends OutputPath>(
  video: OutputPath,
  outputs: readonly T[],
): T | undefined {
  const danmu = outputs.filter((output) => output.format === 'DANMU_XML');
  const stem = pathStem(video.file_path);
  const exact = danmu.find((output) => pathStem(output.file_path) === stem);
  if (exact) return exact;

  const name = baseName(stem);
  const sameName = danmu.filter(
    (output) => baseName(pathStem(output.file_path)) === name,
  );
  return sameName.length === 1 ? sameName[0] : undefined;
}
