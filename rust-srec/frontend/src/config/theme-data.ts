import type { ThemeCategory, ThemePreset } from '@/types/theme';
import type { ColorTheme } from '@/types/theme-customizer';
import { curatedThemePresets } from '@/config/curated-theme-presets';
import { shadcnThemePresets } from '@/config/shadcn-ui-theme-presets';

/**
 * Combined lookup table of every built-in theme preset (curated design styles,
 * iconic developer palettes, and classic shadcn accent presets).
 */
export const allThemePresets: Record<string, ThemePreset> = {
  ...curatedThemePresets,
  ...shadcnThemePresets,
};

function toColorTheme(
  key: string,
  preset: ThemePreset,
  defaultCategory: ThemeCategory,
): ColorTheme {
  return {
    name: preset.label || key,
    tagline: preset.tagline,
    category: preset.category ?? defaultCategory,
    value: key,
    preset: {
      label: preset.label,
      tagline: preset.tagline,
      category: preset.category ?? defaultCategory,
      styles: {
        light: preset.styles.light as Record<string, string>,
        dark: preset.styles.dark as Record<string, string>,
      },
    },
  };
}

export const colorThemes: ColorTheme[] = [
  ...Object.entries(curatedThemePresets).map(([key, preset]) =>
    toColorTheme(key, preset, 'featured'),
  ),
  ...Object.entries(shadcnThemePresets).map(([key, preset]) =>
    toColorTheme(key, preset, 'classic'),
  ),
];

export const themeById: Record<string, ColorTheme> = Object.fromEntries(
  colorThemes.map((theme) => [theme.value, theme]),
);

/** Curated set surfaced in the header quick-switcher popover. */
export const QUICK_THEME_IDS = [
  'orange',
  'obsidian',
  'liquid-glass',
  'warm-paper',
  'neo-brutalism',
  'tokyo-night',
  'catppuccin',
  'soft-pop',
] as const;

export function resolveActivePresetId(presetId: string): string {
  return presetId in allThemePresets ? presetId : 'orange';
}

export function getThemeCategory(presetId: string): ThemeCategory {
  return themeById[resolveActivePresetId(presetId)]?.category ?? 'classic';
}
