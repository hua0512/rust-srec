import * as React from 'react';

import {
  getThemeCacheId,
  LEGACY_VARS_CACHE_KEY,
  THEME_CSS_CACHE_KEY,
  USER_THEME_STYLE_ID,
} from '@/lib/theme-script';
import {
  sanitizeCssVarName,
  sanitizeCssVarValue,
  scheduleThemeColorMetaSync,
} from '@/lib/theme-css';
import { allThemePresets, resolveActivePresetId } from '@/config/theme-data';
import {
  isPristineThemeSettings,
  STORAGE_KEY_SETTINGS,
  useThemeSettings,
  type ThemeSettingsSnapshot,
} from '@/store/theme-settings';

function withDerivedVars(vars: Record<string, string>): Record<string, string> {
  const next = { ...vars };

  // The stylesheet defines these for the default theme, so a theme that leaves
  // one out would otherwise show the default theme's color.
  const fallbacks: Record<string, string> = {
    'primary-text': 'primary',
    sidebar: 'background',
    'sidebar-foreground': 'foreground',
    'sidebar-primary': 'primary',
    'sidebar-primary-foreground': 'primary-foreground',
    'sidebar-accent': 'accent',
    'sidebar-accent-foreground': 'accent-foreground',
    'sidebar-border': 'border',
    'sidebar-ring': 'ring',
  };

  for (const [key, fallbackKey] of Object.entries(fallbacks)) {
    if (next[key] !== undefined) continue;
    const fallbackValue = next[fallbackKey];
    if (fallbackValue !== undefined) {
      next[key] = fallbackValue;
    }
  }

  return next;
}

/**
 * Resolve the full CSS variable map for a given mode (light/dark).
 * `radius` (when explicitly overridden) applies to both modes; `modeOverrides`
 * apply only to their respective mode on top of any legacy shared `overrides`.
 */
function resolveVars(
  settings: ThemeSettingsSnapshot,
  isDark: boolean,
): Record<string, string> {
  const modeKey = isDark ? 'dark' : 'light';
  const presetKey = resolveActivePresetId(settings.preset);
  const isImported = settings.base === 'imported' && settings.importedTheme;
  const baseVars = (
    isImported
      ? settings.importedTheme![modeKey]
      : allThemePresets[presetKey].styles[modeKey]
  ) as Record<string, string>;

  const resolved = withDerivedVars(baseVars);
  if (isImported && baseVars['font-sans'] && !resolved['theme-font-sans']) {
    resolved['theme-font-sans'] = baseVars['font-sans'];
  }
  if (settings.radius) {
    resolved.radius = settings.radius;
  }
  const overrides = {
    ...settings.overrides,
    ...settings.modeOverrides?.[modeKey],
  };
  // A custom primary color applies to text and icons too.
  if (overrides.primary !== undefined) {
    resolved['primary-text'] = overrides.primary;
  }
  return { ...resolved, ...overrides };
}

/**
 * Compile settings into the user-theme stylesheet. The selectors are
 * deliberately over-specific — `:root:root:not(.dark)` and `:root:root.dark`
 * (both 0-3-0) beat the stylesheet's `:root`/`.dark` (0-1-0) — so the element
 * wins the cascade regardless of where it sits relative to the styles.css
 * <link>. That matters because the blocking script inserts it during parse,
 * before Vite's stylesheet link exists in the DOM on desktop. The two
 * selectors are also mutually exclusive: a key present only in the light map
 * (import-modal.tsx parses :root and .dark sections independently, so
 * imported themes can be asymmetric) must not match `html.dark` and override
 * the stylesheet's `.dark` fallback while dark mode is active.
 */
function compileThemeCss(settings: ThemeSettingsSnapshot): string {
  const block = (vars: Record<string, string>) => {
    const parts: string[] = [];
    for (const [rawKey, rawValue] of Object.entries(vars)) {
      const key = sanitizeCssVarName(rawKey);
      const value = sanitizeCssVarValue(rawValue);
      if (key && value) {
        parts.push(`--${key}:${value};`);
      }
    }
    return parts.join('');
  };
  return `:root:root:not(.dark){${block(resolveVars(settings, false))}}\n:root:root.dark{${block(resolveVars(settings, true))}}`;
}

/**
 * Apply every settings-derived side effect for one snapshot: the live
 * `<style id="user-theme-vars">` element, `<meta name="theme-color">`, and the
 * pre-paint `theme-css-cache`.
 *
 * Compiles the css exactly once and drives both sinks from it. Runs
 * synchronously from the store subscription below (inside the same zustand
 * `setState` that the persist middleware uses to write `theme-settings`), so:
 *   - the css cache and the persisted settings are always written together —
 *     a reload can never observe new settings paired with stale cached css;
 *   - the live `<style>` element updates without a React render, so dragging
 *     a color picker does not recompile twice or re-render this component.
 */
let applyRevision = 0;

function applyThemeSideEffects(settings: ThemeSettingsSnapshot): void {
  if (typeof document === 'undefined') return;
  applyRevision++;

  // The blocking script (theme-script.ts) can run both at parse time and when
  // the router evaluates head() scripts after hydration. It guards against
  // creating a duplicate itself, but keep the invariant enforced here too:
  // getElementById below only ever updates the first element, so any extra
  // element later in <head> would win the cascade with equal specificity and
  // freeze the visible theme. Drop everything but the first before updating.
  const duplicates = document.querySelectorAll(
    `style[id="${USER_THEME_STYLE_ID}"]`,
  );
  for (let i = 1; i < duplicates.length; i++) duplicates[i].remove();

  const existing = document.getElementById(USER_THEME_STYLE_ID);

  if (isPristineThemeSettings(settings)) {
    existing?.remove();
    try {
      if (localStorage.getItem(THEME_CSS_CACHE_KEY) !== null) {
        localStorage.removeItem(THEME_CSS_CACHE_KEY);
      }
    } catch {
      // localStorage unavailable
    }
    scheduleThemeColorMetaSync();
    return;
  }

  const css = compileThemeCss(settings);

  if (existing) {
    if (existing.textContent !== css) existing.textContent = css;
  } else {
    const el = document.createElement('style');
    el.id = USER_THEME_STYLE_ID;
    el.textContent = css;
    document.head.appendChild(el);
  }

  try {
    const payload = JSON.stringify({ v: getThemeCacheId(), css });
    if (localStorage.getItem(THEME_CSS_CACHE_KEY) !== payload) {
      localStorage.setItem(THEME_CSS_CACHE_KEY, payload);
    }
  } catch {
    // full or unavailable — next load falls back to stylesheet defaults
  }

  scheduleThemeColorMetaSync();
}

// Register once at module load: zustand's persist middleware writes
// `theme-settings` synchronously inside each setter, and subscribers fire
// within that same `setState`, so the css cache stays in lockstep with the
// persisted settings. The store module is imported during SSR, so guard on
// the browser.
if (typeof window !== 'undefined') {
  useThemeSettings.subscribe((state) => applyThemeSideEffects(state));
}

export function ThemeSettingsSync() {
  React.useEffect(() => {
    // One-time migration from the retired inline-style token system: drop its
    // cache key and strip inline --* vars from <html> (left by an old blocking
    // script during a mixed-version deploy window, they would permanently
    // shadow the user-theme <style> element). --reveal-* geometry belongs to
    // use-circular-transition and must survive.
    try {
      localStorage.removeItem(LEGACY_VARS_CACHE_KEY);
    } catch {
      // localStorage unavailable
    }
    const rootStyle = document.documentElement.style;
    for (let i = rootStyle.length - 1; i >= 0; i--) {
      const prop = rootStyle[i];
      if (prop.startsWith('--') && !prop.startsWith('--reveal-')) {
        rootStyle.removeProperty(prop);
      }
    }

    const before = applyRevision;
    void useThemeSettings.persist.rehydrate();
    // rehydrate() runs through setState and fires the subscription whenever
    // persisted state exists; only apply explicitly if rehydrate was a no-op
    // (e.g. a pristine session holding a stale cache or cache-id bump).
    if (applyRevision === before) {
      applyThemeSideEffects(useThemeSettings.getState());
    }
  }, []);

  // Cross-tab: re-read persisted settings when another tab writes them —
  // mirrors what theme-provider.tsx does for the mode key. rehydrate() runs
  // through setState, so the subscription refreshes this tab's <style> + cache.
  React.useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === STORAGE_KEY_SETTINGS) {
        void useThemeSettings.persist.rehydrate();
      }
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }, []);

  return null;
}
