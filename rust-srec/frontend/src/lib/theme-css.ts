import type { ImportedTheme } from '@/types/theme-customizer';

const CSS_VAR_NAME_RE = /^[a-zA-Z0-9-]{1,64}$/;
const UNSAFE_CSS_VALUE_RE =
  /[{};]|\/\*|\*\/|<\/|@import|expression\s*\(|javascript:|url\s*\(/i;
/** Legacy Tailwind v3 / shadcn bare HSL triplets (e.g. `222.2 84% 4.9%` or `0 0% 100% / 80%`). */
const BARE_HSL_TRIPLET_RE =
  /^\d+(?:\.\d+)?(?:deg|rad|grad|turn)?\s+\d+(?:\.\d+)?%\s+\d+(?:\.\d+)?%(?:\s*\/\s*[\d.]+%?)?$/;

function hasBalancedParens(value: string): boolean {
  let depth = 0;
  for (let i = 0; i < value.length; i++) {
    const ch = value[i];
    if (ch === '(') depth++;
    else if (ch === ')') {
      depth--;
      if (depth < 0) return false;
    }
  }
  return depth === 0;
}

/**
 * Normalize and validate a CSS custom property name (with or without leading `--`).
 * Returns the bare token name (without `--`), or `null` if invalid.
 */
export function sanitizeCssVarName(raw: string): string | null {
  const trimmed = raw.trim();
  const name = trimmed.startsWith('--') ? trimmed.slice(2) : trimmed;
  return CSS_VAR_NAME_RE.test(name) ? name : null;
}

/**
 * Sanitize a user-supplied CSS custom property value so it can never break out
 * of a `:root:root{...}` rule block or inject external requests / rules.
 * Strips a single trailing semicolon (common when pasting from DevTools).
 */
export function sanitizeCssVarValue(raw: string): string | null {
  let cleaned = raw.replace(/\s+/g, ' ').trim();
  if (cleaned.endsWith(';')) {
    cleaned = cleaned.slice(0, -1).trim();
  }
  if (!cleaned || cleaned.length > 1024) return null;
  if (UNSAFE_CSS_VALUE_RE.test(cleaned)) return null;
  if (!hasBalancedParens(cleaned)) return null;
  return cleaned;
}

/**
 * Wrap legacy Tailwind v3 bare HSL triplets (`222.2 84% 4.9%`) in `hsl(...)`
 * so pasted shadcn v3 themes work under Tailwind v4.
 */
export function normalizeImportedCssValue(raw: string): string | null {
  const sanitized = sanitizeCssVarValue(raw);
  if (!sanitized) return null;
  if (BARE_HSL_TRIPLET_RE.test(sanitized)) {
    return `hsl(${sanitized})`;
  }
  return sanitized;
}

function collectDeclarations(
  blockBody: string,
  target: Record<string, string>,
): { added: number; skipped: number } {
  let added = 0;
  let skipped = 0;
  for (const [, rawName, rawValue] of blockBody.matchAll(
    /--([^\s:;{}]+)\s*:\s*([^;{}]+)(?:;|$)/g,
  )) {
    const name = sanitizeCssVarName(rawName);
    const value = normalizeImportedCssValue(rawValue);
    if (name && value) {
      target[name] = value;
      added++;
    } else {
      skipped++;
    }
  }
  return { added, skipped };
}

export interface ParsedImportedTheme {
  theme: ImportedTheme;
  count: number;
  skippedCount: number;
}

/**
 * Parse `:root` / `:root, :host` (light) and `.dark` / `[data-theme="dark"]`
 * (dark) blocks from pasted shadcn/ui or tweakcn CSS. Supports multiple blocks
 * per mode, strips comments, converts legacy v3 HSL triplets, and rejects
 * unsafe declarations.
 */
export function parseImportedThemeCss(rawCss: string): ParsedImportedTheme {
  const withoutComments = rawCss.replace(/\/\*[\s\S]*?\*\//g, '');
  const light: Record<string, string> = {};
  const dark: Record<string, string> = {};
  let added = 0;
  let skipped = 0;

  const lightBlocks = withoutComments.matchAll(
    /(?:^|[\s,}])(?::root(?:\s*,\s*:host)?)\s*\{([^{}]*)\}/gi,
  );
  for (const match of lightBlocks) {
    const res = collectDeclarations(match[1], light);
    added += res.added;
    skipped += res.skipped;
  }

  const darkBlocks = withoutComments.matchAll(
    /(?:^|[\s,}])(?:\.dark|\[data-theme\s*=\s*['"]?dark['"]?\])\s*\{([^{}]*)\}/gi,
  );
  for (const match of darkBlocks) {
    const res = collectDeclarations(match[1], dark);
    added += res.added;
    skipped += res.skipped;
  }

  // If the user pasted raw `--var: val;` lines without any selector block,
  // accept them into the light map as long as there are no brace blocks.
  if (added === 0 && !withoutComments.includes('{')) {
    const res = collectDeclarations(withoutComments, light);
    added += res.added;
    skipped += res.skipped;
  }

  return {
    theme: { light, dark },
    count: added,
    skippedCount: skipped,
  };
}

let colorCanvasCtx: CanvasRenderingContext2D | null | undefined;

function getColorCanvasCtx(): CanvasRenderingContext2D | null {
  if (colorCanvasCtx !== undefined) return colorCanvasCtx;
  if (typeof document === 'undefined') {
    colorCanvasCtx = null;
    return null;
  }
  try {
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    colorCanvasCtx = canvas.getContext('2d', { willReadFrequently: true });
  } catch {
    colorCanvasCtx = null;
  }
  return colorCanvasCtx;
}

function toHexByte(n: number): string {
  return n.toString(16).padStart(2, '0');
}

/**
 * Convert any browser-supported CSS color (`oklch(...)`, `hsl(...)`, `rgb(...)`,
 * `#rgb`, `#rrggbb`) into a 6-digit `#rrggbb` hex string, or `null` when it
 * cannot be resolved in the current environment.
 */
export function cssColorToHex(color: string): string | null {
  const trimmed = color.trim();
  if (!trimmed) return null;
  if (/^#[0-9a-f]{6}$/i.test(trimmed)) return trimmed.toLowerCase();
  const shortHex = trimmed.match(/^#([0-9a-f]{3})$/i);
  if (shortHex) {
    const [r, g, b] = shortHex[1].split('');
    return `#${r}${r}${g}${g}${b}${b}`.toLowerCase();
  }

  const ctx = getColorCanvasCtx();
  if (!ctx) return null;
  try {
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = '#000000';
    ctx.fillStyle = trimmed;
    ctx.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = ctx.getImageData(0, 0, 1, 1).data;
    if (a === 0 && trimmed.toLowerCase() !== 'transparent') return null;
    return `#${toHexByte(r)}${toHexByte(g)}${toHexByte(b)}`;
  } catch {
    return null;
  }
}

/**
 * Keep `<meta name="theme-color">` aligned with the active document background
 * so mobile browser chrome and PWA status bars match the current theme & mode.
 */
export function syncThemeColorMeta(): void {
  if (typeof document === 'undefined' || typeof window === 'undefined') return;
  const meta = document.querySelector<HTMLMetaElement>(
    'meta[name="theme-color"]',
  );
  if (!meta) return;

  const rawBg = window
    .getComputedStyle(document.documentElement)
    .getPropertyValue('--background')
    .trim();
  if (!rawBg) return;

  const hex = cssColorToHex(rawBg);
  if (hex && meta.content !== hex) {
    meta.content = hex;
  }
}

let themeColorRafId: number | null = null;

/**
 * Coalesce `<meta name="theme-color">` updates onto the next animation frame so
 * toggling classes or stylesheets during commit / View Transition capture never
 * forces a synchronous style recalculation.
 */
export function scheduleThemeColorMetaSync(): void {
  if (typeof window === 'undefined') return;
  if (typeof window.requestAnimationFrame !== 'function') {
    syncThemeColorMeta();
    return;
  }
  if (themeColorRafId !== null) return;
  themeColorRafId = window.requestAnimationFrame(() => {
    themeColorRafId = null;
    syncThemeColorMeta();
  });
}
