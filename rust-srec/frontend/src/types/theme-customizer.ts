import type { ThemeCategory } from './theme';

/**
 * Theme shape the customizer works with: every CSS variable is present as a
 * plain string. Distinct from `ThemePreset` in `types/theme.ts`, which models
 * the sparse, partially-specified presets stored with a theme.
 */
export interface ThemeCustomizerPreset {
  label?: string;
  tagline?: string;
  category?: ThemeCategory;
  styles: {
    light: Record<string, string>;
    dark: Record<string, string>;
  };
}

export interface ColorTheme {
  name: string;
  tagline?: string;
  category: ThemeCategory;
  value: string;
  preset: ThemeCustomizerPreset;
}

export interface RadiusOption {
  name: string;
  value: string | null;
}

export interface BrandColor {
  name: string;
  cssVar: string;
}

export interface ImportedTheme {
  light: Record<string, string>;
  dark: Record<string, string>;
}
