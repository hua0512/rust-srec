export const MAX_CUSTOM_HEADERS = 32;

export interface CustomHeaderRow {
  key: string;
  value: string;
}

export interface QuickHeaderValues {
  referer?: string;
  userAgent?: string;
  cookie?: string;
}

/**
 * Count how many quick-entry header fields currently hold a non-empty value.
 */
export function countFilledQuickHeaders(
  quick: QuickHeaderValues,
  showCookie = true,
): number {
  let count = 0;
  if (quick.referer?.trim()) count += 1;
  if (quick.userAgent?.trim()) count += 1;
  if (showCookie && quick.cookie?.trim()) count += 1;
  return count;
}

/**
 * Return the index of the first custom header row that has only a name or only
 * a value filled in, or `-1` when every row is either complete or blank.
 */
export function findIncompleteHeaderRowIndex(
  rows: readonly CustomHeaderRow[],
): number {
  return rows.findIndex((row) => {
    const hasKey = row.key.trim().length > 0;
    const hasValue = row.value.trim().length > 0;
    return hasKey !== hasValue;
  });
}

/**
 * Merge quick-entry headers (`Referer`, `User-Agent`, `Cookie`) and arbitrary
 * key/value rows into a clean header record. Explicit custom rows take
 * precedence over quick fields when their names match case-insensitively.
 * Returns `undefined` when no non-empty headers are present.
 */
export function buildCustomHeaders(
  quick: QuickHeaderValues,
  rows: readonly CustomHeaderRow[],
): Record<string, string> | undefined {
  const entries = new Map<string, { key: string; value: string }>();

  const set = (rawKey: string, rawValue: string | undefined) => {
    const key = rawKey.trim();
    const value = rawValue?.trim() ?? '';
    if (!key || !value) return;
    entries.set(key.toLowerCase(), { key, value });
  };

  set('Referer', quick.referer);
  set('User-Agent', quick.userAgent);
  set('Cookie', quick.cookie);

  for (const row of rows) {
    set(row.key, row.value);
  }

  if (entries.size === 0) return undefined;

  const result: Record<string, string> = {};
  for (const { key, value } of entries.values()) {
    result[key] = value;
  }
  return result;
}

/**
 * Merge header records case-insensitively so later maps override earlier
 * entries even when key casing differs (e.g. `cookie` vs `Cookie`).
 * Returns `undefined` when no non-empty entries remain.
 */
export function mergeHeadersCaseInsensitive(
  ...maps: ReadonlyArray<Record<string, string> | undefined>
): Record<string, string> | undefined {
  const entries = new Map<string, { key: string; value: string }>();
  for (const map of maps) {
    if (!map) continue;
    for (const [rawKey, rawValue] of Object.entries(map)) {
      const key = rawKey.trim();
      const value = rawValue.trim();
      if (!key || !value) continue;
      entries.set(key.toLowerCase(), { key, value });
    }
  }
  if (entries.size === 0) return undefined;
  const result: Record<string, string> = {};
  for (const { key, value } of entries.values()) {
    result[key] = value;
  }
  return result;
}

/**
 * Parse a multi-line textarea of URLs for batch direct downloads: trims
 * whitespace and ignores blank lines or `#` comment lines.
 */
export function parseBatchUrlLines(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith('#'));
}
