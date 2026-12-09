import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';

import type { ResolvedMode } from '@/lib/theme-config';
import type { ImportedTheme } from '@/types/theme-customizer';

export type ThemeBase = 'preset' | 'imported';

export type ModeOverrides = {
  light: Record<string, string>;
  dark: Record<string, string>;
};

export type ThemeSettingsState = {
  base: ThemeBase;
  preset: string;
  /** Optional corner radius override; `null` defers to the active theme's own radius. */
  radius: string | null;
  /** Legacy mode-agnostic overrides (preserved for backward compatibility). */
  overrides: Record<string, string>;
  /** Mode-scoped color overrides so light and dark tweaks never break each other's contrast. */
  modeOverrides: ModeOverrides;
  importedTheme: ImportedTheme | null;

  setPreset: (preset: string) => void;
  setRadius: (radius: string | null) => void;
  setOverride: (cssVar: string, value: string, mode?: ResolvedMode) => void;
  clearOverrides: (mode?: ResolvedMode) => void;
  clearCustomizations: () => void;
  setImportedTheme: (theme: ImportedTheme | null) => void;
  reset: () => void;
};

/** Persisted-fields subset of ThemeSettingsState (everything but actions). */
export type ThemeSettingsSnapshot = Pick<
  ThemeSettingsState,
  'base' | 'preset' | 'radius' | 'overrides' | 'modeOverrides' | 'importedTheme'
>;

const EMPTY_MODE_OVERRIDES: ModeOverrides = { light: {}, dark: {} };

/** Exported so ThemeSettingsSync can detect pristine settings (no user-theme
 *  <style> element needed — styles.css already carries these values, which
 *  theme-default-drift.test.ts enforces). */
export const DEFAULT_SETTINGS: ThemeSettingsSnapshot = {
  base: 'preset',
  preset: 'orange',
  radius: null,
  overrides: {},
  modeOverrides: { light: {}, dark: {} },
  importedTheme: null,
};

const LEGACY_DEFAULT_RADIUS = '0.625rem';

/** localStorage key of the persisted store; ThemeSettingsSync listens for
 *  cross-tab `storage` events on it. */
export const STORAGE_KEY_SETTINGS = 'theme-settings';

function normalizeCssVar(cssVar: string): string {
  return cssVar.startsWith('--') ? cssVar.slice(2) : cssVar;
}

export function getModeOverrides(
  state: Pick<ThemeSettingsSnapshot, 'overrides' | 'modeOverrides'>,
  mode: ResolvedMode,
): Record<string, string> {
  const scoped = state.modeOverrides?.[mode];
  if (
    Object.keys(state.overrides).length === 0 &&
    (!scoped || Object.keys(scoped).length === 0)
  ) {
    return {};
  }
  return {
    ...state.overrides,
    ...scoped,
  };
}

export function countThemeCustomizations(
  state: Pick<ThemeSettingsSnapshot, 'radius' | 'overrides' | 'modeOverrides'>,
  mode?: ResolvedMode,
): { overrides: number; total: number } {
  const overrideCount = mode
    ? Object.keys(getModeOverrides(state, mode)).length
    : new Set([
        ...Object.keys(state.overrides),
        ...Object.keys(state.modeOverrides?.light ?? {}),
        ...Object.keys(state.modeOverrides?.dark ?? {}),
      ]).size;
  return {
    overrides: overrideCount,
    total: overrideCount + (state.radius !== null ? 1 : 0),
  };
}

export function isPristineThemeSettings(
  settings: ThemeSettingsSnapshot,
): boolean {
  return (
    settings.base === DEFAULT_SETTINGS.base &&
    settings.preset === DEFAULT_SETTINGS.preset &&
    settings.radius === DEFAULT_SETTINGS.radius &&
    Object.keys(settings.overrides).length === 0 &&
    Object.keys(settings.modeOverrides?.light ?? {}).length === 0 &&
    Object.keys(settings.modeOverrides?.dark ?? {}).length === 0 &&
    settings.importedTheme === null
  );
}

export const useThemeSettings = create(
  persist<ThemeSettingsState>(
    (set, get) => ({
      ...DEFAULT_SETTINGS,
      setPreset: (preset) => {
        const state = get();
        if (
          state.base === 'preset' &&
          state.preset === preset &&
          state.importedTheme === null
        ) {
          return;
        }
        set({ preset, base: 'preset', importedTheme: null });
      },
      setRadius: (radius) => {
        if (get().radius === radius) return;
        set({ radius });
      },
      setOverride: (cssVar, value, mode) => {
        const key = normalizeCssVar(cssVar);
        if (!mode) {
          set((state) => {
            const nextShared = { ...state.overrides };
            if (!value) {
              if (
                !(key in nextShared) &&
                !(key in state.modeOverrides.light) &&
                !(key in state.modeOverrides.dark)
              ) {
                return state;
              }
              delete nextShared[key];
              const nextLight = { ...state.modeOverrides.light };
              const nextDark = { ...state.modeOverrides.dark };
              delete nextLight[key];
              delete nextDark[key];
              return {
                overrides: nextShared,
                modeOverrides: { light: nextLight, dark: nextDark },
              };
            }
            if (nextShared[key] === value) return state;
            nextShared[key] = value;
            return { overrides: nextShared };
          });
          return;
        }

        const otherMode: ResolvedMode = mode === 'dark' ? 'light' : 'dark';
        set((state) => {
          const current =
            state.modeOverrides[mode][key] ?? state.overrides[key] ?? '';
          if (current === value) return state;

          const nextShared = { ...state.overrides };
          const nextLight = { ...state.modeOverrides.light };
          const nextDark = { ...state.modeOverrides.dark };
          const targetMap = mode === 'dark' ? nextDark : nextLight;
          const otherMap = otherMode === 'dark' ? nextDark : nextLight;

          // If this key previously lived in legacy shared `overrides`, split it
          // into the opposite mode before modifying the active mode so tuning
          // one mode does not silently wipe the other.
          if (key in nextShared) {
            if (!(key in otherMap)) {
              otherMap[key] = nextShared[key];
            }
            delete nextShared[key];
          }

          if (!value) {
            delete targetMap[key];
          } else {
            targetMap[key] = value;
          }

          return {
            overrides: nextShared,
            modeOverrides: { light: nextLight, dark: nextDark },
          };
        });
      },
      clearOverrides: (mode) => {
        if (!mode) {
          const state = get();
          if (
            Object.keys(state.overrides).length === 0 &&
            Object.keys(state.modeOverrides.light).length === 0 &&
            Object.keys(state.modeOverrides.dark).length === 0
          ) {
            return;
          }
          set({ overrides: {}, modeOverrides: { light: {}, dark: {} } });
          return;
        }

        const otherMode: ResolvedMode = mode === 'dark' ? 'light' : 'dark';
        set((state) => {
          const nextOther = {
            ...state.overrides,
            ...state.modeOverrides[otherMode],
          };
          return {
            overrides: {},
            modeOverrides:
              mode === 'dark'
                ? { light: nextOther, dark: {} }
                : { light: {}, dark: nextOther },
          };
        });
      },
      clearCustomizations: () => {
        const state = get();
        if (
          state.radius === null &&
          Object.keys(state.overrides).length === 0 &&
          Object.keys(state.modeOverrides.light).length === 0 &&
          Object.keys(state.modeOverrides.dark).length === 0
        ) {
          return;
        }
        set({
          radius: null,
          overrides: {},
          modeOverrides: { light: {}, dark: {} },
        });
      },
      setImportedTheme: (theme) =>
        set((state) => ({
          importedTheme: theme,
          base: theme
            ? 'imported'
            : state.base === 'imported'
              ? 'preset'
              : state.base,
        })),
      reset: () =>
        set({
          ...DEFAULT_SETTINGS,
          overrides: {},
          modeOverrides: { light: {}, dark: {} },
        }),
    }),
    {
      name: STORAGE_KEY_SETTINGS,
      version: 3,
      storage: createJSONStorage(() => localStorage),
      skipHydration: true,
      migrate: (persistedState, version) => {
        const state = persistedState as
          | Partial<ThemeSettingsSnapshot>
          | undefined;
        if (!state || typeof state !== 'object') {
          return {
            ...DEFAULT_SETTINGS,
            overrides: {},
            modeOverrides: { ...EMPTY_MODE_OVERRIDES },
          } as ThemeSettingsState;
        }
        let next: Partial<ThemeSettingsSnapshot> = { ...state };
        // Version 0 stored the default preset under the key 'default'; remap it
        // to the current default preset while keeping explicit picks.
        if (version < 1 && next.preset === 'default') {
          next = {
            ...next,
            preset: DEFAULT_SETTINGS.preset,
          };
        }
        // Earlier versions persisted '0.625rem' as the default radius, which
        // shadowed each theme's own geometry; map that default to `null` while
        // preserving explicit user overrides.
        if (version < 2 && next.radius === LEGACY_DEFAULT_RADIUS) {
          next = {
            ...next,
            radius: null,
          };
        }
        // Version 3 introduces mode-scoped overrides (`modeOverrides.light/dark`).
        // Split any legacy shared `overrides` into both modes so existing
        // customizations keep the same visual output while allowing per-mode edits.
        if (version < 3) {
          const legacyOverrides =
            next.overrides && typeof next.overrides === 'object'
              ? next.overrides
              : {};
          next = {
            ...next,
            overrides: {},
            modeOverrides: {
              light: { ...legacyOverrides, ...next.modeOverrides?.light },
              dark: { ...legacyOverrides, ...next.modeOverrides?.dark },
            },
          };
        }
        if (!next.modeOverrides || typeof next.modeOverrides !== 'object') {
          next = { ...next, modeOverrides: { light: {}, dark: {} } };
        }
        if (!next.overrides || typeof next.overrides !== 'object') {
          next = { ...next, overrides: {} };
        }
        return next as ThemeSettingsState;
      },
    },
  ),
);
