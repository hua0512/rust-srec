import * as React from 'react';
import { Check, Code2, Palette, Sparkles } from 'lucide-react';
import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';

import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { getThemeCategory, resolveActivePresetId } from '@/config/theme-data';
import type { ResolvedMode } from '@/lib/theme-config';
import { cn } from '@/lib/utils';
import type { ThemeCategory } from '@/types/theme';
import type { ColorTheme } from '@/types/theme-customizer';

const THEME_TAGLINE_DESCRIPTORS: Record<string, MessageDescriptor> = {
  obsidian: msg({ message: 'OLED · Sharp 1px', context: 'theme-tagline' }),
  'liquid-glass': msg({
    message: 'Nordic · Frosted glass',
    context: 'theme-tagline',
  }),
  'warm-paper': msg({
    message: 'Claude · Editorial',
    context: 'theme-tagline',
  }),
  'neo-brutalism': msg({
    message: 'Bold ink · Hard shadow',
    context: 'theme-tagline',
  }),
  'soft-pop': msg({
    message: 'Clay · Pastel plush',
    context: 'theme-tagline',
  }),
  supabase: msg({
    message: 'Graphite · Emerald',
    context: 'theme-tagline',
  }),
  'amethyst-haze': msg({
    message: 'T3 · Violet bloom',
    context: 'theme-tagline',
  }),
  caffeine: msg({
    message: 'Espresso · Caramel',
    context: 'theme-tagline',
  }),
  'sakura-twilight': msg({
    message: 'Plum · Blossom glow',
    context: 'theme-tagline',
  }),
  'retro-terminal': msg({
    message: 'Phosphor · Monospace',
    context: 'theme-tagline',
  }),
  'ember-studio': msg({
    message: 'Signature · Warm glow',
    context: 'theme-tagline',
  }),
  catppuccin: msg({
    message: 'Latte & Mocha',
    context: 'theme-tagline',
  }),
  'tokyo-night': msg({
    message: 'Storm · Neon indigo',
    context: 'theme-tagline',
  }),
  'rose-pine': msg({
    message: 'Dawn & Soho moon',
    context: 'theme-tagline',
  }),
  gruvbox: msg({
    message: 'Retro · Warm groove',
    context: 'theme-tagline',
  }),
  kanagawa: msg({
    message: 'Lotus & Great Wave',
    context: 'theme-tagline',
  }),
  nord: msg({
    message: 'Arctic · Polar night',
    context: 'theme-tagline',
  }),
  dracula: msg({
    message: 'Gothic · Vivid violet',
    context: 'theme-tagline',
  }),
  everforest: msg({
    message: 'Matcha · Pine calm',
    context: 'theme-tagline',
  }),
};

function getVar(
  vars: Record<string, string>,
  key: string,
  fallbackKey?: string,
) {
  return vars[key] ?? (fallbackKey ? vars[fallbackKey] : undefined);
}

/** Scale a theme's CSS rem/px radius into a proportional thumbnail radius (px). */
function previewRadius(raw: string | undefined, factor = 0.55): string {
  if (!raw) return '5px';
  const match = raw.trim().match(/^([\d.]+)(rem|px)$/);
  if (!match) return '5px';
  const num = Number.parseFloat(match[1]);
  const px = match[2] === 'rem' ? num * 16 : num;
  return `${Math.max(1, Math.min(10, Math.round(px * factor)))}px`;
}

const ThemeMiniPreview = React.memo(function ThemeMiniPreview({
  theme,
  mode,
}: {
  theme: ColorTheme;
  mode: ResolvedMode;
}) {
  const vars = theme.preset.styles[mode];
  const bg = getVar(vars, 'background') ?? '#111111';
  const fg = getVar(vars, 'foreground') ?? '#ffffff';
  const card = getVar(vars, 'card-surface', 'card') ?? bg;
  const cardSolid = getVar(vars, 'card') ?? bg;
  const sidebar = getVar(vars, 'sidebar', 'background') ?? bg;
  const primary = getVar(vars, 'primary') ?? '#f97316';
  const border =
    getVar(vars, 'card-border', 'border') ?? 'rgba(128,128,128,0.25)';
  const sidebarBorder = getVar(vars, 'sidebar-border', 'border') ?? border;
  const destructive = getVar(vars, 'destructive') ?? '#ef4444';
  const chart2 = getVar(vars, 'chart-2', 'accent') ?? primary;
  const chart3 = getVar(vars, 'chart-3', 'secondary') ?? primary;

  const isHardShadow = Boolean(vars['card-shadow']?.startsWith('4px 4px 0px'));
  const borderWidth = vars['card-border-width'] === '2px' ? '1.5px' : '1px';
  const miniShadow = isHardShadow
    ? `2px 2px 0px ${border}`
    : vars['card-shadow'] && vars['card-shadow'] !== 'none'
      ? '0 2px 6px -2px rgba(0, 0, 0, 0.14)'
      : 'none';
  const radius = previewRadius(vars.radius, 0.55);
  const innerRadius = previewRadius(vars.radius, 0.4);
  const bgImage = vars['body-bg-image'];
  const bgSize = vars['body-bg-size'] ? '10px 10px' : undefined;
  const sidebarActiveBg =
    getVar(vars, 'sidebar-active-bg') ??
    `color-mix(in oklab, ${primary} 22%, transparent)`;
  const sidebarActiveFg = getVar(vars, 'sidebar-active-fg') ?? primary;
  const sidebarActiveBorder =
    getVar(vars, 'sidebar-active-border') ?? 'transparent';

  return (
    <div
      aria-hidden="true"
      className="relative aspect-[16/10] w-full overflow-hidden border p-1.5 flex gap-1.5 select-none [contain:layout_style]"
      style={{
        backgroundColor: bg,
        backgroundImage: bgImage,
        backgroundSize: bgSize,
        borderColor: border,
        borderWidth,
        borderRadius: radius,
      }}
    >
      {/* Mini sidebar */}
      <div
        className="w-[24%] shrink-0 flex flex-col justify-between p-1.5 border"
        style={{
          backgroundColor: sidebar,
          borderColor: sidebarBorder,
          borderWidth,
          borderRadius: innerRadius,
        }}
      >
        <div className="space-y-1.5">
          <div className="flex items-center gap-1">
            <span
              className="size-2 shrink-0"
              style={{ backgroundColor: primary, borderRadius: innerRadius }}
            />
            <span
              className="h-1 flex-1 rounded-full opacity-55"
              style={{ backgroundColor: fg }}
            />
          </div>
          <div className="space-y-1 pt-0.5">
            <div
              className="h-2 w-full flex items-center px-1"
              style={{
                background: sidebarActiveBg,
                borderColor: sidebarActiveBorder,
                borderStyle: 'solid',
                borderWidth: sidebarActiveBorder !== 'transparent' ? '1px' : 0,
                borderRadius: innerRadius,
              }}
            >
              <span
                className="h-1 w-2/3 rounded-full"
                style={{ backgroundColor: sidebarActiveFg }}
              />
            </div>
            <div className="px-1 space-y-1">
              <div
                className="h-1 w-4/5 rounded-full opacity-25"
                style={{ backgroundColor: fg }}
              />
              <div
                className="h-1 w-3/5 rounded-full opacity-20"
                style={{ backgroundColor: fg }}
              />
            </div>
          </div>
        </div>
        <div
          className="h-1 w-1/2 rounded-full opacity-20"
          style={{ backgroundColor: fg }}
        />
      </div>

      {/* Mini dashboard canvas */}
      <div className="flex-1 min-w-0 flex flex-col gap-1.5">
        {/* Mini header bar */}
        <div className="flex items-center justify-between gap-1 px-0.5 pt-0.5">
          <div
            className="h-1.5 w-10 rounded-full opacity-40"
            style={{ backgroundColor: fg }}
          />
          <span
            className="h-2 px-1.5 rounded-full inline-flex items-center gap-0.5"
            style={{
              backgroundColor: `color-mix(in oklab, ${destructive} 22%, ${cardSolid})`,
            }}
          >
            <span
              className="size-1 rounded-full"
              style={{ backgroundColor: destructive }}
            />
            <span
              className="h-0.5 w-2 rounded-full"
              style={{ backgroundColor: destructive }}
            />
          </span>
        </div>

        {/* Mini KPI row */}
        <div className="grid grid-cols-3 gap-1">
          {[primary, chart2, chart3].map((dotColor, idx) => (
            <div
              key={idx}
              className="p-1.5 space-y-1"
              style={{
                backgroundColor: card,
                borderColor: border,
                borderStyle: 'solid',
                borderWidth,
                borderRadius: innerRadius,
                boxShadow: miniShadow,
              }}
            >
              <div className="flex items-center justify-between">
                <span
                  className="h-1 w-5 rounded-full opacity-25"
                  style={{ backgroundColor: fg }}
                />
                <span
                  className="size-1.5 rounded-full"
                  style={{ backgroundColor: dotColor }}
                />
              </div>
              <div
                className="h-1.5 w-7 rounded-full opacity-75"
                style={{ backgroundColor: fg }}
              />
            </div>
          ))}
        </div>

        {/* Mini active recording panel */}
        <div
          className="flex-1 px-1.5 py-1 flex items-center justify-between gap-2"
          style={{
            backgroundColor: card,
            borderColor: border,
            borderStyle: 'solid',
            borderWidth,
            borderRadius: innerRadius,
            boxShadow: miniShadow,
          }}
        >
          <div className="space-y-1 flex-1 min-w-0">
            <div
              className="h-1.5 w-3/5 rounded-full opacity-60"
              style={{ backgroundColor: fg }}
            />
            <div
              className="h-1 w-4/5 rounded-full opacity-25"
              style={{ backgroundColor: fg }}
            />
          </div>
          <span
            className="h-3.5 w-7 shrink-0"
            style={{
              backgroundColor: primary,
              borderRadius: innerRadius,
              boxShadow: isHardShadow ? `1.5px 1.5px 0px ${border}` : undefined,
            }}
          />
        </div>
      </div>
    </div>
  );
});

const ThemeCard = React.memo(function ThemeCard({
  theme,
  tagline,
  mode,
  selected,
  onSelect,
}: {
  theme: ColorTheme;
  tagline?: string;
  mode: ResolvedMode;
  selected: boolean;
  onSelect: (value: string) => void;
}) {
  const vars = theme.preset.styles[mode];
  const swatches = [
    getVar(vars, 'primary') ?? 'transparent',
    getVar(vars, 'chart-2', 'accent') ?? 'transparent',
    getVar(vars, 'card', 'background') ?? 'transparent',
  ];

  return (
    <button
      type="button"
      onClick={() => onSelect(theme.value)}
      aria-pressed={selected}
      className={cn(
        'group relative flex flex-col rounded-xl border-solid [border-width:var(--control-border-width,1px)] p-2 text-left transition-all cursor-pointer outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50',
        selected
          ? 'border-primary bg-primary/[0.08] ring-2 ring-primary/25 [box-shadow:var(--control-shadow,0_1px_2px_0_rgb(0_0_0/0.05))]'
          : 'border-border/70 bg-card/55 hover:border-primary/45 hover:bg-muted/30',
      )}
    >
      <div className="relative w-full">
        <ThemeMiniPreview theme={theme} mode={mode} />
        {selected ? (
          <span
            aria-hidden="true"
            className="absolute -top-1 -right-1 flex size-5 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-sm ring-2 ring-background"
          >
            <Check className="size-3 stroke-[2.75]" />
          </span>
        ) : null}
      </div>

      <div className="flex items-center justify-between gap-2 px-1 pt-2 pb-0.5 min-w-0">
        <div className="min-w-0">
          <div className="text-[13px] font-semibold tracking-tight text-foreground truncate leading-snug">
            {theme.name}
          </div>
          {tagline ? (
            <div className="text-[11px] text-muted-foreground truncate leading-tight">
              {tagline}
            </div>
          ) : null}
        </div>
        <span
          aria-hidden="true"
          className="flex shrink-0 items-center -space-x-1"
        >
          {swatches.map((color, index) => (
            <span
              key={index}
              className="size-3 rounded-full ring-1 ring-black/15 dark:ring-white/20"
              style={{ backgroundColor: color }}
            />
          ))}
        </span>
      </div>
    </button>
  );
});

const CATEGORY_TABS: ReadonlyArray<{
  id: ThemeCategory;
  icon: React.ComponentType<{ className?: string }>;
  label: React.ReactNode;
}> = [
  {
    id: 'featured',
    icon: Sparkles,
    label: <Trans>Featured Styles</Trans>,
  },
  {
    id: 'developer',
    icon: Code2,
    label: <Trans>Developer Palettes</Trans>,
  },
  {
    id: 'classic',
    icon: Palette,
    label: <Trans>Classic Colors</Trans>,
  },
];

function initialTabForPreset(value: string | null): ThemeCategory {
  return value && value !== 'orange' ? getThemeCategory(value) : 'featured';
}

export const ThemePresetPicker = React.memo(function ThemePresetPicker({
  themes,
  value,
  resolvedMode,
  onValueChange,
}: {
  themes: ColorTheme[];
  value: string | null;
  resolvedMode: ResolvedMode;
  onValueChange: (value: string) => void;
}) {
  const { i18n } = useLingui();
  const effectiveValue = value !== null ? resolveActivePresetId(value) : null;
  const activeCategory = effectiveValue
    ? getThemeCategory(effectiveValue)
    : null;
  const userPickedTabRef = React.useRef(false);
  const [tab, setTab] = React.useState<ThemeCategory>(() =>
    initialTabForPreset(effectiveValue),
  );

  // When a direct page load rehydrates the persisted preset after first paint,
  // switch once to that preset's tab unless the user has already picked one.
  React.useEffect(() => {
    if (userPickedTabRef.current) return;
    const nextTab = initialTabForPreset(effectiveValue);
    if (nextTab !== tab) setTab(nextTab);
  }, [effectiveValue, tab]);

  const handleTabChange = React.useCallback((next: string) => {
    userPickedTabRef.current = true;
    setTab(next as ThemeCategory);
  }, []);

  const grouped = React.useMemo(() => {
    const byCategory: Record<ThemeCategory, ColorTheme[]> = {
      featured: [],
      developer: [],
      classic: [],
    };
    for (const theme of themes) {
      byCategory[theme.category].push(theme);
    }
    return byCategory;
  }, [themes]);

  return (
    <Tabs value={tab} onValueChange={handleTabChange} className="gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <TabsList className="h-auto flex-wrap gap-1 bg-muted/60 p-1">
          {CATEGORY_TABS.map(({ id, icon: Icon, label }) => {
            const hasActive = activeCategory === id;
            return (
              <TabsTrigger
                key={id}
                value={id}
                className="cursor-pointer gap-1.5 px-3 py-1.5 text-xs font-medium"
              >
                <Icon className="size-3.5" aria-hidden="true" />
                <span>{label}</span>
                <span className="text-[10px] text-muted-foreground tabular-nums">
                  {grouped[id].length}
                </span>
                {hasActive ? (
                  <span
                    aria-hidden="true"
                    className="size-1.5 rounded-full bg-primary"
                  />
                ) : null}
              </TabsTrigger>
            );
          })}
        </TabsList>
      </div>

      {CATEGORY_TABS.map(({ id }) => (
        <TabsContent key={id} value={id} className="mt-0">
          <div className="grid grid-cols-1 @sm:grid-cols-2 @2xl:grid-cols-3 @4xl:grid-cols-4 @6xl:grid-cols-5 gap-3">
            {grouped[id].map((theme) => {
              const descriptor = THEME_TAGLINE_DESCRIPTORS[theme.value];
              const tagline = descriptor ? i18n._(descriptor) : theme.tagline;
              return (
                <ThemeCard
                  key={theme.value}
                  theme={theme}
                  tagline={tagline}
                  mode={resolvedMode}
                  selected={effectiveValue === theme.value}
                  onSelect={onValueChange}
                />
              );
            })}
          </div>
        </TabsContent>
      ))}
    </Tabs>
  );
});
