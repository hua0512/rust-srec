export type ThemeCategory = 'featured' | 'developer' | 'classic';

export type ThemeStyleProps = {
  background: string;
  foreground: string;
  card: string;
  'card-foreground': string;
  'card-surface'?: string;
  'card-border'?: string;
  'card-border-width'?: string;
  'card-shadow'?: string;
  'card-hover-shadow'?: string;
  'card-backdrop'?: string;
  'header-surface'?: string;
  'header-border'?: string;
  'header-backdrop'?: string;
  'sidebar-backdrop'?: string;
  'sidebar-active-bg'?: string;
  'sidebar-active-fg'?: string;
  'sidebar-active-border'?: string;
  'sidebar-active-shadow'?: string;
  'sidebar-active-indicator'?: string;
  'control-border'?: string;
  'control-border-width'?: string;
  'control-shadow'?: string;
  'control-press-shift'?: string;
  'badge-radius'?: string;
  'icon-btn-radius'?: string;
  'body-bg-image'?: string;
  'body-bg-size'?: string;
  'theme-font-sans'?: string;
  popover: string;
  'popover-foreground': string;
  primary: string;
  /** Primary-colored text and icons, when `primary` itself is too dark or
   *  too light to read on the background. Falls back to `primary`. */
  'primary-text'?: string;
  'primary-foreground': string;
  secondary: string;
  'secondary-foreground': string;
  muted: string;
  'muted-foreground': string;
  accent: string;
  'accent-foreground': string;
  destructive: string;
  'destructive-foreground': string;
  border: string;
  input: string;
  ring: string;
  'chart-1': string;
  'chart-2': string;
  'chart-3': string;
  'chart-4': string;
  'chart-5': string;
  sidebar: string;
  'sidebar-foreground': string;
  'sidebar-primary': string;
  'sidebar-primary-foreground': string;
  'sidebar-accent': string;
  'sidebar-accent-foreground': string;
  'sidebar-border': string;
  'sidebar-ring': string;
  'font-sans': string;
  'font-serif': string;
  'font-mono': string;
  radius: string;
  'shadow-color'?: string;
  'shadow-opacity'?: string;
  'shadow-blur'?: string;
  'shadow-spread'?: string;
  'shadow-offset-x'?: string;
  'shadow-offset-y'?: string;
  'letter-spacing'?: string;
  spacing?: string;
};

export type ThemeStyles = {
  light: Partial<ThemeStyleProps>;
  dark: Partial<ThemeStyleProps>;
};

export type ThemePreset = {
  source?: 'SAVED' | 'BUILT_IN';
  createdAt?: string;
  label?: string;
  tagline?: string;
  category?: ThemeCategory;
  styles: ThemeStyles;
};
