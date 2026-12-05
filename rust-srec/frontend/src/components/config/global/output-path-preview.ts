export const TEMPLATE_TOKENS = [
  '{streamer}',
  '{title}',
  '{platform}',
  '%Y',
  '%m',
  '%d',
  '%H',
  '%M',
  '%S',
] as const;

export const FORMAT_PRESETS = ['flv', 'mp4', 'mkv', 'ts'] as const;

const PREVIEW_SAMPLE_VALUES: ReadonlyArray<readonly [string, string]> = [
  ['{streamer}', 'demo_streamer'],
  ['{title}', 'Evening Stream'],
  ['{platform}', 'twitch'],
  ['%Y', '2026'],
  ['%m', '04'],
  ['%d', '18'],
  ['%H', '20'],
  ['%M', '30'],
  ['%S', '00'],
];

function applyPreviewTokens(input: string): string {
  let result = input;
  for (const [token, sample] of PREVIEW_SAMPLE_VALUES) {
    result = result.replaceAll(token, sample);
  }
  return result;
}

function normalizePreviewFolder(folder: string, separator: '/' | '\\'): string {
  const trimmed = folder.trim();
  if (!trimmed) return '';

  if (separator === '\\') {
    const isUnc = trimmed.startsWith('\\\\');
    const collapsed = trimmed.replace(/[\\/]+/g, '\\');
    const restored = isUnc ? `\\${collapsed}` : collapsed;
    return restored.replace(/\\+$/, '');
  }

  const collapsed = trimmed.replace(/[\\/]+/g, '/');
  if (collapsed === '/') return '/';
  return collapsed.replace(/\/+$/, '');
}

/**
 * Renders a deterministic example recording path from the configured folder,
 * filename template, and container format for live preview in Global Settings.
 */
export function buildOutputPathPreview({
  outputFolder,
  filenameTemplate,
  format,
}: {
  outputFolder?: string | null;
  filenameTemplate?: string | null;
  format?: string | null;
}): string {
  const rawFolder = outputFolder ?? '';
  const separator: '/' | '\\' = rawFolder.includes('\\') ? '\\' : '/';

  const resolvedFolder = normalizePreviewFolder(
    applyPreviewTokens(rawFolder),
    separator,
  );

  const rawTemplate = (filenameTemplate ?? '').trim();
  const resolvedTemplate = applyPreviewTokens(rawTemplate)
    .replace(/^[\\/]+|[\\/]+$/g, '')
    .trim();
  const baseName = resolvedTemplate || 'recording';

  const cleanFormat = (format ?? '').trim().replace(/^\.+/, '');
  const filename = cleanFormat ? `${baseName}.${cleanFormat}` : baseName;

  if (!resolvedFolder) return filename;
  if (resolvedFolder === '/') return `/${filename}`;
  return `${resolvedFolder}${separator}${filename}`;
}
