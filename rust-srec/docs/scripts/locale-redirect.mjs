export const LOCALE_STORAGE_KEY = 'rs-docs-locale';
export const LOCALE_SESSION_OVERRIDE_KEY = 'rs-docs-locale-override';
export const LOCALE_REDIRECT_SCRIPT_ID = 'rs-locale-redirect';

function safeJson(value) {
  return JSON.stringify(value).replace(/</g, '\\u003c');
}

function normalizeBasePath(basePath = '/') {
  const withLeading = basePath.startsWith('/') ? basePath : `/${basePath}`;
  return withLeading.endsWith('/') ? withLeading : `${withLeading}/`;
}

/**
 * Generates an inline pre-paint script for the root homepage (`/`).
 *
 * Precedence:
 * 1. Per-tab session override (set by legacy `/en/` redirect so explicit visits stay in English)
 * 2. Saved user choice in `localStorage` (set when clicking the navbar language switcher)
 * 3. Browser `navigator.languages` / `navigator.language` priority-ordered BCP 47 match
 */
export function buildRootLocaleRedirectScript(localesConfig, basePath = '/') {
  if (!Array.isArray(localesConfig) || localesConfig.length <= 1) {
    return '';
  }

  const base = normalizeBasePath(basePath);
  const defaultLocale =
    localesConfig.find((item) => item.default)?.code ?? localesConfig[0].code;
  const locales = localesConfig.map((item) => [
    item.code,
    (item.langAttr ?? item.code).toLowerCase(),
  ]);

  return [
    '(() => {',
    `const base = ${safeJson(base)};`,
    'const p = window.location.pathname;',
    'if (p !== base && p !== base + "index.html" && (base === "/" || p !== base.slice(0, -1))) return;',
    `const def = ${safeJson(defaultLocale)};`,
    `const locs = ${safeJson(locales)};`,
    'const codes = new Set(locs.map((l) => l[0]));',
    'const read = (s, k) => { try { return window[s].getItem(k); } catch { return null; } };',
    `let target = read("sessionStorage", ${safeJson(LOCALE_SESSION_OVERRIDE_KEY)}) || read("localStorage", ${safeJson(LOCALE_STORAGE_KEY)});`,
    'if (!target || !codes.has(target)) {',
    '  target = def;',
    '  const langs = navigator.languages && navigator.languages.length ? navigator.languages : [navigator.language || ""];',
    '  for (const raw of langs) {',
    '    if (!raw) continue;',
    '    const tag = String(raw).toLowerCase().replace(/_/g, "-");',
    '    const exact = locs.find((l) => l[1] === tag || l[0].toLowerCase() === tag);',
    '    if (exact) { target = exact[0]; break; }',
    '    const primary = tag.split("-")[0];',
    '    const byPrimary = locs.find((l) => l[0].toLowerCase() === primary || l[1].split("-")[0] === primary);',
    '    if (byPrimary) { target = byPrimary[0]; break; }',
    '  }',
    '}',
    'if (target !== def) {',
    '  window.location.replace(base + target + "/" + window.location.search + window.location.hash);',
    '}',
    '})();',
  ].join('\n');
}

export function buildRootLocaleRedirectTag(localesConfig, basePath = '/') {
  const script = buildRootLocaleRedirectScript(localesConfig, basePath);
  if (!script) return '';
  return `<script id="${LOCALE_REDIRECT_SCRIPT_ID}">\n${script}\n    </script>`;
}

export function buildLegacyDefaultLocaleOverrideScript(defaultLocale) {
  return `try { window.sessionStorage.setItem(${safeJson(LOCALE_SESSION_OVERRIDE_KEY)}, ${safeJson(defaultLocale)}); } catch {}`;
}
