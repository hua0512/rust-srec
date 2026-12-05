import { z } from 'zod';
import { paginated } from './common';

// --- Logging Configuration Schemas ---

/** Available logging module info */
export const LogModuleInfoSchema = z.object({
  name: z.string(),
  description: z.string(),
});

/** Logging configuration response from API */
export const LoggingConfigResponseSchema = z.object({
  filter: z.string(),
  available_modules: z.array(LogModuleInfoSchema),
});

/** Request to update logging filter */
export const UpdateLogFilterRequestSchema = z.object({
  filter: z.string(),
});

/** Log levels available for configuration */
export const LOG_LEVELS = [
  'trace',
  'debug',
  'info',
  'warn',
  'error',
  'off',
] as const;
export type LogLevel = (typeof LOG_LEVELS)[number];

const LOG_LEVEL_SET: ReadonlySet<string> = new Set(LOG_LEVELS);

const MODULE_TARGET_PATTERN =
  /^[A-Za-z_][A-Za-z0-9_-]*(?:::[A-Za-z_][A-Za-z0-9_-]*)*$/;

/** Whether a string is a valid tracing log level (case-insensitive). */
export function isLogLevel(value: string): value is LogLevel {
  return LOG_LEVEL_SET.has(value.toLowerCase());
}

/** Whether a string is a valid Rust tracing crate or module path target. */
export function isValidModuleTarget(value: string): boolean {
  const trimmed = value.trim();
  return (
    trimmed.length > 0 &&
    !isLogLevel(trimmed) &&
    MODULE_TARGET_PATTERN.test(trimmed)
  );
}

/** Parsed module filter entry */
export interface ModuleFilter {
  module: string;
  level: LogLevel;
}

/**
 * Lossless structured view of a tracing `EnvFilter` directive string.
 *
 * Preserves bare global fallback levels (such as `warn`) and complex span
 * directives (such as `rust_srec[download]=trace`) alongside standard
 * `module=level` entries so editing module rows never drops advanced rules.
 */
export interface ParsedLogFilter {
  defaultLevel: LogLevel | null;
  modules: ModuleFilter[];
  extraDirectives: string[];
}

/**
 * Split a filter directive on top-level commas while ignoring commas inside
 * `[...]` span filters or `{...}` field filters.
 */
export function splitFilterTokens(filter: string): string[] {
  const tokens: string[] = [];
  let start = 0;
  let bracketDepth = 0;
  let braceDepth = 0;

  for (let i = 0; i < filter.length; i++) {
    const ch = filter[i];
    if (ch === '[') bracketDepth++;
    else if (ch === ']') bracketDepth = Math.max(0, bracketDepth - 1);
    else if (ch === '{') braceDepth++;
    else if (ch === '}') braceDepth = Math.max(0, braceDepth - 1);
    else if (ch === ',' && bracketDepth === 0 && braceDepth === 0) {
      const token = filter.slice(start, i).trim();
      if (token) tokens.push(token);
      start = i + 1;
    }
  }

  const tail = filter.slice(start).trim();
  if (tail) tokens.push(tail);
  return tokens;
}

/** Parse a tracing `EnvFilter` directive string into structured state. */
export function parseLogFilterState(filter: string): ParsedLogFilter {
  let defaultLevel: LogLevel | null = null;
  const modules: ModuleFilter[] = [];
  const moduleIndices = new Map<string, number>();
  const extraDirectives: string[] = [];

  for (const token of splitFilterTokens(filter)) {
    const hasSpanSyntax =
      token.includes('[') ||
      token.includes(']') ||
      token.includes('{') ||
      token.includes('}');

    if (hasSpanSyntax) {
      extraDirectives.push(token);
      continue;
    }

    const eqIndex = token.indexOf('=');
    if (eqIndex === -1) {
      const lower = token.toLowerCase();
      if (isLogLevel(lower)) {
        defaultLevel = lower;
      } else {
        extraDirectives.push(token);
      }
      continue;
    }

    const mod = token.slice(0, eqIndex).trim();
    const rawLevel = token.slice(eqIndex + 1).trim();
    const lowerLevel = rawLevel.toLowerCase();

    if (mod && !rawLevel.includes('=') && isLogLevel(lowerLevel)) {
      const existingIndex = moduleIndices.get(mod);
      if (existingIndex !== undefined) {
        modules[existingIndex] = { module: mod, level: lowerLevel };
      } else {
        moduleIndices.set(mod, modules.length);
        modules.push({ module: mod, level: lowerLevel });
      }
    } else {
      extraDirectives.push(token);
    }
  }

  return { defaultLevel, modules, extraDirectives };
}

/** Serialize structured filter state back into a tracing `EnvFilter` string. */
export function serializeLogFilterState(state: ParsedLogFilter): string {
  const parts: string[] = [];
  if (state.defaultLevel) {
    parts.push(state.defaultLevel);
  }
  for (const entry of state.modules) {
    const mod = entry.module.trim();
    if (mod) parts.push(`${mod}=${entry.level}`);
  }
  for (const extra of state.extraDirectives) {
    const trimmed = extra.trim();
    if (trimmed) parts.push(trimmed);
  }
  return parts.join(',');
}

export type RawDirectiveValidationError =
  | { kind: 'empty' }
  | { kind: 'unbalanced_brackets' }
  | { kind: 'invalid_token'; token: string };

/**
 * Client-side syntax check for raw `EnvFilter` input before applying it to the
 * visual editor. Catches common mistakes early while still allowing valid span
 * directives; the server performs authoritative `EnvFilter` validation on save.
 */
export function validateRawFilterDirective(
  raw: string,
): RawDirectiveValidationError | null {
  const trimmed = raw.trim();
  if (!trimmed) return { kind: 'empty' };

  let bracketDepth = 0;
  let braceDepth = 0;
  for (const ch of trimmed) {
    if (ch === '[') bracketDepth++;
    else if (ch === ']') {
      if (bracketDepth === 0) return { kind: 'unbalanced_brackets' };
      bracketDepth--;
    } else if (ch === '{') braceDepth++;
    else if (ch === '}') {
      if (braceDepth === 0) return { kind: 'unbalanced_brackets' };
      braceDepth--;
    }
  }
  if (bracketDepth !== 0 || braceDepth !== 0) {
    return { kind: 'unbalanced_brackets' };
  }

  const tokens = splitFilterTokens(trimmed);
  if (tokens.length === 0) return { kind: 'empty' };

  for (const token of tokens) {
    if (token.includes('[') || token.includes('{')) {
      continue;
    }
    const eqIndex = token.indexOf('=');
    if (eqIndex === -1) {
      if (!isLogLevel(token) && !MODULE_TARGET_PATTERN.test(token)) {
        return { kind: 'invalid_token', token };
      }
      continue;
    }
    const mod = token.slice(0, eqIndex).trim();
    const rawLevel = token.slice(eqIndex + 1).trim();
    if (
      !mod ||
      !rawLevel ||
      rawLevel.includes('=') ||
      !MODULE_TARGET_PATTERN.test(mod) ||
      !isLogLevel(rawLevel)
    ) {
      return { kind: 'invalid_token', token };
    }
  }

  return null;
}

/** Quick presets matching common operational logging setups. */
export const LOG_FILTER_PRESETS = {
  default: 'rust_srec=info,sqlx=warn,mesio_engine=info,flv=info,hls=info',
  debug:
    'rust_srec=debug,mesio_engine=debug,platforms_parser=debug,flv=debug,hls=debug,sqlx=warn',
  quiet: 'rust_srec=warn,sqlx=error,mesio_engine=warn,flv=warn,hls=warn',
} as const;

export type LogFilterPresetId = keyof typeof LOG_FILTER_PRESETS;

const PARSED_PRESETS: ReadonlyArray<{
  id: LogFilterPresetId;
  modules: ReadonlyMap<string, LogLevel>;
}> = (Object.entries(LOG_FILTER_PRESETS) as [LogFilterPresetId, string][]).map(
  ([id, directive]) => ({
    id,
    modules: new Map(
      parseLogFilterState(directive).modules.map((entry) => [
        entry.module,
        entry.level,
      ]),
    ),
  }),
);

/** Return the matching preset ID if `state` has the exact same module levels (order-insensitive). */
export function matchLogFilterPreset(
  state: ParsedLogFilter,
): LogFilterPresetId | null {
  if (state.defaultLevel !== null || state.extraDirectives.length > 0) {
    return null;
  }
  for (const preset of PARSED_PRESETS) {
    if (state.modules.length !== preset.modules.size) continue;
    if (
      state.modules.every(
        (entry) => preset.modules.get(entry.module) === entry.level,
      )
    ) {
      return preset.id;
    }
  }
  return null;
}

/** Parse filter directive string into simple `module=level` entries. */
export function parseFilterDirective(filter: string): ModuleFilter[] {
  return parseLogFilterState(filter).modules;
}

/** Serialize module filters back to directive string */
export function serializeFilterDirective(filters: ModuleFilter[]): string {
  return serializeLogFilterState({
    defaultLevel: null,
    modules: filters,
    extraDirectives: [],
  });
}

// --- Log Files Schemas ---

/** Log file info from API */
export const LogFileInfoSchema = z.object({
  date: z.string(),
  filename: z.string(),
  size_bytes: z.number(),
});
export type LogFileInfo = z.infer<typeof LogFileInfoSchema>;

/** Log files list response */
export const LogFilesResponseSchema = paginated(LogFileInfoSchema);

/** Archive token response */
export const ArchiveTokenResponseSchema = z.object({
  token: z.string(),
  expires_at: z.string(),
});
