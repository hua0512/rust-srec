import type { RadiusOption, BrandColor } from '@/types/theme-customizer';

// Semantic corner radius overrides; `null` lets the active theme apply its own radius.
export const radiusOptions: RadiusOption[] = [
  { name: 'Theme', value: null },
  { name: 'Sharp', value: '0.25rem' },
  { name: 'Balanced', value: '0.625rem' },
  { name: 'Rounded', value: '0.875rem' },
  { name: 'Plush', value: '1.125rem' },
];

// Brand & surface CSS variables exposed in the collapsible Color Overrides panel.
export const baseColors: BrandColor[] = [
  { name: 'Primary', cssVar: '--primary' },
  { name: 'Primary Foreground', cssVar: '--primary-foreground' },
  { name: 'Secondary', cssVar: '--secondary' },
  { name: 'Secondary Foreground', cssVar: '--secondary-foreground' },
  { name: 'Accent', cssVar: '--accent' },
  { name: 'Accent Foreground', cssVar: '--accent-foreground' },
  { name: 'Muted', cssVar: '--muted' },
  { name: 'Muted Foreground', cssVar: '--muted-foreground' },
];
