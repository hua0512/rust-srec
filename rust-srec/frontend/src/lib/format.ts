/**
 * Options for formatting utilities
 */
export interface FormatOptions {
  /** Number of decimal places (default: 2) */
  decimals?: number;
  /** Compact format: "1.5h" instead of "1h 30m" (default: false) */
  compact?: boolean;
  /** Always show seconds even for long durations (default: false) */
  showSeconds?: boolean;
  /** Keep trailing zeros after the decimal point for stable tabular layout (default: false) */
  fixedDecimals?: boolean;
  /** Value to display for null/undefined/zero (default varies by function) */
  nullValue?: string;
}

export interface FormattedQuantity {
  value: string;
  unit: string;
}

const BYTE_UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB', 'EB', 'ZB', 'YB'];

/**
 * Format bytes into separate numeric and unit parts (e.g., `{ value: "1.50", unit: "GB" }`).
 */
export function formatBytesParts(
  bytes: number | bigint | null | undefined,
  options: FormatOptions = {},
): FormattedQuantity {
  const { decimals = 2, fixedDecimals = false } = options;

  if (bytes == null) return { value: '0', unit: 'B' };

  const numBytes = Number(bytes);
  if (!Number.isFinite(numBytes) || numBytes <= 0) {
    return { value: '0', unit: 'B' };
  }

  const k = 1024;
  const dm = decimals < 0 ? 0 : decimals;
  let unitIndex =
    numBytes < 1
      ? 0
      : Math.min(Math.floor(Math.log2(numBytes) / 10), BYTE_UNITS.length - 1);

  if (unitIndex === 0) {
    const rounded = Math.round(numBytes);
    if (rounded < k) {
      return { value: String(rounded), unit: BYTE_UNITS[0] };
    }
    unitIndex = 1;
  }

  let scaled = numBytes / Math.pow(k, unitIndex);
  let fixed = scaled.toFixed(dm);
  // Promote values like 1023.999 KB that round up to 1024.00 into the next unit.
  if (Number(fixed) >= k && unitIndex + 1 < BYTE_UNITS.length) {
    unitIndex += 1;
    scaled = numBytes / Math.pow(k, unitIndex);
    fixed = scaled.toFixed(dm);
  }

  return {
    value: fixedDecimals ? fixed : String(parseFloat(fixed)),
    unit: BYTE_UNITS[unitIndex],
  };
}

/**
 * Format bytes to human-readable string (e.g., "1.5 GB")
 */
export function formatBytes(
  bytes: number | bigint | null | undefined,
  options: FormatOptions = {},
): string {
  const { nullValue = '0 B' } = options;

  if (bytes == null || !bytes) return nullValue;
  const numBytes = Number(bytes);
  if (!Number.isFinite(numBytes) || numBytes < 0.5) return nullValue;

  const { value, unit } = formatBytesParts(numBytes, options);
  return `${value} ${unit}`;
}

/**
 * The units a duration is written in: days, hours and minutes, with seconds
 * only under an hour unless `showSeconds` is set. Rounded to whole seconds
 * before it is split, so 119.6 s carries into 2 minutes instead of leaving
 * 60 seconds behind.
 */
export function durationUnits(
  seconds: number,
  { showSeconds = false }: { showSeconds?: boolean } = {},
): { days: number; hours: number; minutes: number; seconds: number } {
  const total = Math.round(seconds);
  return {
    days: Math.floor(total / 86400),
    hours: Math.floor((total % 86400) / 3600),
    minutes: Math.floor((total % 3600) / 60),
    seconds: total < 3600 || showSeconds ? total % 60 : 0,
  };
}

/**
 * Format duration in seconds to human-readable string
 * Supports milliseconds, seconds, minutes, hours, and days
 */
export function formatDuration(
  seconds: number | null | undefined,
  options: FormatOptions = {},
): string {
  const {
    compact = false,
    nullValue = '-',
    decimals = 1,
    showSeconds = false,
  } = options;

  if (seconds == null || seconds === 0) return nullValue;

  // Sub-second: show milliseconds
  if (seconds < 1) {
    return `${Math.round(seconds * 1000)}ms`;
  }

  // Compact mode: show as decimal with largest unit
  if (compact) {
    if (seconds < 60) return `${seconds.toFixed(decimals)}s`;
    if (seconds < 3600) return `${(seconds / 60).toFixed(decimals)}m`;
    if (seconds < 86400) return `${(seconds / 3600).toFixed(decimals)}h`;
    return `${(seconds / 86400).toFixed(decimals)}d`;
  }

  // Verbose mode: show multiple units
  if (Math.round(seconds) < 60) {
    return `${seconds.toFixed(decimals)}s`;
  }

  const units = durationUnits(seconds, { showSeconds });
  const parts: string[] = [];
  if (units.days > 0) parts.push(`${units.days}d`);
  if (units.hours > 0) parts.push(`${units.hours}h`);
  if (units.minutes > 0) parts.push(`${units.minutes}m`);
  if (units.seconds > 0) parts.push(`${units.seconds}s`);

  return parts.join(' ');
}

/**
 * Format a duration in seconds as a clock timecode ("MM:SS" or "HH:MM:SS").
 * Set `alwaysShowHours` to keep the leading "00:" for durations under an hour.
 */
export function formatTimecode(
  seconds: number,
  { alwaysShowHours = false }: { alwaysShowHours?: boolean } = {},
): string {
  const total = Number.isFinite(seconds) ? Math.max(0, Math.floor(seconds)) : 0;
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const parts =
    alwaysShowHours || hours > 0 ? [hours, minutes, secs] : [minutes, secs];
  return parts.map((part) => String(part).padStart(2, '0')).join(':');
}

/**
 * Format bytes per second into separate numeric and unit parts (e.g., `{ value: "1.50", unit: "MB/s" }`).
 */
export function formatSpeedParts(
  bytesPerSec: number | null | undefined,
  options: FormatOptions = {},
): FormattedQuantity {
  const { value, unit } = formatBytesParts(bytesPerSec, options);
  return { value, unit: `${unit}/s` };
}

/**
 * Format bytes per second to human-readable speed (e.g., "1.5 MB/s")
 */
export function formatSpeed(
  bytesPerSec: number | null | undefined,
  options: FormatOptions = {},
): string {
  const { nullValue = '0 B/s' } = options;

  if (
    bytesPerSec == null ||
    !Number.isFinite(bytesPerSec) ||
    bytesPerSec < 0.5
  ) {
    return nullValue;
  }

  const { value, unit } = formatSpeedParts(bytesPerSec, options);
  return `${value} ${unit}`;
}

/**
 * Format a stream bitrate in bits per second as whole kilobits (e.g., "2500 kbps").
 * Returns undefined for a missing or zero bitrate.
 */
export function formatBitrate(
  bitsPerSec: number | null | undefined,
): string | undefined {
  return bitsPerSec ? `${Math.round(bitsPerSec / 1000)} kbps` : undefined;
}

/**
 * Final path component of a file path, handling both `/` and `\` separators.
 * Returns the input unchanged when it contains no separator.
 */
export function basename(path: string): string {
  const idx = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  return idx >= 0 ? path.slice(idx + 1) : path;
}

/**
 * Everything before the final path component, handling both `/` and `\`
 * separators. Returns an empty string when the input has no separator, and the
 * lone separator when the file sits at the root.
 */
export function dirname(path: string): string {
  const idx = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  if (idx < 0) return '';
  return idx === 0 ? path.slice(0, 1) : path.slice(0, idx);
}

/**
 * Remove null and undefined values from an object or array recursively. The
 * result is typed as the input, whose nullable fields it leaves absent.
 */
export function removeEmpty<T>(obj: T): T {
  return removeEmptyValues(obj) as T;
}

function removeEmptyValues(obj: unknown): unknown {
  if (Array.isArray(obj)) {
    return obj
      .map((v) => removeEmptyValues(v))
      .filter((v) => v !== null && v !== undefined);
  }
  if (obj !== null && typeof obj === 'object') {
    return Object.fromEntries(
      Object.entries(obj)
        .map(([k, v]) => [k, removeEmptyValues(v)])
        .filter(([, v]) => v !== null && v !== undefined),
    );
  }
  return obj;
}
