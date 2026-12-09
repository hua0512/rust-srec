import * as React from 'react';
import { createLazyFileRoute } from '@tanstack/react-router';
import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import {
  ChevronRight,
  Code2,
  Monitor,
  Moon,
  Palette,
  RotateCcw,
  SlidersHorizontal,
  Sun,
} from 'lucide-react';
import { useShallow } from 'zustand/react/shallow';

import { ColorPicker } from '@/components/color-picker';
import { LanguageSettingsCard } from '@/components/config/appearance/language-settings-card';
import { SettingsCard } from '@/components/config/settings-card';
import { ImportModal } from '@/components/layout/themes/import-modal';
import { ThemePresetPicker } from '@/components/layout/themes/theme-preset-picker';
import { useTheme } from '@/components/providers/theme-provider';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Disclosure,
  DisclosureContent,
  DisclosureTrigger,
} from '@/components/ui/disclosure';
import { Separator } from '@/components/ui/separator';
import { baseColors, radiusOptions } from '@/config/theme-customizer-constants';
import {
  colorThemes,
  resolveActivePresetId,
  themeById,
} from '@/config/theme-data';
import { useCircularTransition } from '@/hooks/use-circular-transition';
import type { Mode } from '@/lib/theme-config';
import { cn } from '@/lib/utils';
import {
  countThemeCustomizations,
  getModeOverrides,
  isPristineThemeSettings,
  useThemeSettings,
} from '@/store/theme-settings';
import type { ImportedTheme } from '@/types/theme-customizer';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/theme')({
  component: ConfigTheme,
});

const MODE_OPTIONS: ReadonlyArray<{
  value: Mode;
  icon: React.ComponentType<{ className?: string }>;
  label: React.ReactNode;
}> = [
  { value: 'light', icon: Sun, label: <Trans>Light</Trans> },
  { value: 'dark', icon: Moon, label: <Trans>Dark</Trans> },
  { value: 'system', icon: Monitor, label: <Trans>System</Trans> },
];

const RADIUS_LABEL_DESCRIPTORS: Record<string, MessageDescriptor> = {
  Theme: msg({ message: 'Theme', context: 'corner-radius' }),
  Sharp: msg({ message: 'Sharp', context: 'corner-radius' }),
  Balanced: msg({ message: 'Balanced', context: 'corner-radius' }),
  Rounded: msg({ message: 'Rounded', context: 'corner-radius' }),
  Plush: msg({ message: 'Plush', context: 'corner-radius' }),
};

const BASE_COLOR_LABEL_DESCRIPTORS: Record<string, MessageDescriptor> = {
  '--primary': msg({ message: 'Primary', context: 'theme-color-token' }),
  '--primary-foreground': msg({
    message: 'Primary Foreground',
    context: 'theme-color-token',
  }),
  '--secondary': msg({ message: 'Secondary', context: 'theme-color-token' }),
  '--secondary-foreground': msg({
    message: 'Secondary Foreground',
    context: 'theme-color-token',
  }),
  '--accent': msg({ message: 'Accent', context: 'theme-color-token' }),
  '--accent-foreground': msg({
    message: 'Accent Foreground',
    context: 'theme-color-token',
  }),
  '--muted': msg({ message: 'Muted', context: 'theme-color-token' }),
  '--muted-foreground': msg({
    message: 'Muted Foreground',
    context: 'theme-color-token',
  }),
};

const OVERRIDE_PREVIEW_SWATCHES = [
  'var(--primary)',
  'var(--secondary)',
  'var(--accent)',
  'var(--muted)',
] as const;

const AppearanceActiveBadge = React.memo(function AppearanceActiveBadge() {
  const { base, preset, hasImported } = useThemeSettings(
    useShallow((state) => ({
      base: state.base,
      preset: state.preset,
      hasImported: state.importedTheme !== null,
    })),
  );

  const resolvedPreset = resolveActivePresetId(preset);
  const label =
    base === 'imported' && hasImported
      ? null
      : (themeById[resolvedPreset]?.name ?? resolvedPreset);

  return (
    <Badge
      variant="outline"
      className="border-primary/30 bg-primary/10 text-primary text-[11px] font-medium"
    >
      {label ?? <Trans>Custom CSS</Trans>}
    </Badge>
  );
});

const AppearanceHeaderActions = React.memo(function AppearanceHeaderActions() {
  const { i18n } = useLingui();
  const { mode } = useTheme();
  const { setModeWithReveal } = useCircularTransition();
  const isPristine = useThemeSettings((state) =>
    isPristineThemeSettings(state),
  );
  const reset = useThemeSettings((state) => state.reset);

  return (
    <div className="flex flex-wrap items-center gap-2">
      <div
        role="group"
        aria-label={i18n._(msg`Theme mode`)}
        className="inline-flex items-center gap-0.5 rounded-lg border-solid [border-width:var(--control-border-width,1px)] border-border/60 bg-muted/60 p-1"
      >
        {MODE_OPTIONS.map(({ value, icon: Icon, label }) => {
          const active = mode === value;
          return (
            <button
              key={value}
              type="button"
              aria-pressed={active}
              onClick={(event) => {
                if (active) return;
                setModeWithReveal(value, event);
              }}
              className={cn(
                'inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-all cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
                active
                  ? 'bg-background text-foreground [box-shadow:var(--control-shadow,0_1px_2px_0_rgb(0_0_0/0.05))]'
                  : 'text-muted-foreground hover:text-foreground',
              )}
            >
              <Icon
                className={cn(
                  'size-3.5',
                  active ? 'text-primary' : 'text-muted-foreground',
                )}
                aria-hidden="true"
              />
              <span>{label}</span>
            </button>
          );
        })}
      </div>

      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={isPristine}
        onClick={reset}
        className="cursor-pointer gap-1.5 h-8"
      >
        <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
        <Trans>Reset</Trans>
      </Button>
    </div>
  );
});

const ThemeGallerySection = React.memo(function ThemeGallerySection() {
  const { resolvedMode } = useTheme();
  const { base, preset, hasImported, setPreset, setImportedTheme } =
    useThemeSettings(
      useShallow((state) => ({
        base: state.base,
        preset: state.preset,
        hasImported: state.importedTheme !== null,
        setPreset: state.setPreset,
        setImportedTheme: state.setImportedTheme,
      })),
    );

  const handleClearImported = React.useCallback(() => {
    setImportedTheme(null);
  }, [setImportedTheme]);

  return (
    <>
      {base === 'imported' && hasImported ? (
        <div className="flex items-center justify-between gap-3 rounded-xl border border-primary/30 bg-primary/[0.06] px-3.5 py-2.5">
          <p className="text-xs text-foreground">
            <Trans>Custom imported CSS theme is active.</Trans>
          </p>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={handleClearImported}
            className="cursor-pointer h-7 text-xs"
          >
            <Trans>Clear</Trans>
          </Button>
        </div>
      ) : null}

      <ThemePresetPicker
        themes={colorThemes}
        value={base === 'preset' ? resolveActivePresetId(preset) : null}
        resolvedMode={resolvedMode}
        onValueChange={setPreset}
      />
    </>
  );
});

/**
 * Isolated overrides disclosure so color-picker drags and corner tweaks never
 * trigger re-renders of the theme preview gallery or sibling settings cards.
 */
const ThemeOverridesPanel = React.memo(function ThemeOverridesPanel() {
  const { i18n } = useLingui();
  const { resolvedMode } = useTheme();
  const {
    base,
    preset,
    radius,
    overrides,
    modeOverrides,
    importedTheme,
    setRadius,
    setOverride,
    clearOverrides,
  } = useThemeSettings(
    useShallow((state) => ({
      base: state.base,
      preset: state.preset,
      radius: state.radius,
      overrides: state.overrides,
      modeOverrides: state.modeOverrides,
      importedTheme: state.importedTheme,
      setRadius: state.setRadius,
      setOverride: state.setOverride,
      clearOverrides: state.clearOverrides,
    })),
  );

  const importedThemeId = React.useMemo(
    () => (importedTheme ? JSON.stringify(importedTheme) : 'none'),
    [importedTheme],
  );
  // Deliberately omits overrides: the 8 base color tokens do not reference each
  // other, so dragging one picker keeps the other 7 memoized without re-running
  // getComputedStyle on every frame.
  const themeKey = `${base}:${resolveActivePresetId(preset)}:${importedThemeId}:${resolvedMode}`;

  const activeOverrides = React.useMemo(
    () => getModeOverrides({ overrides, modeOverrides }, resolvedMode),
    [overrides, modeOverrides, resolvedMode],
  );
  const activeOverrideCount = Object.keys(activeOverrides).length;
  const { overrides: totalOverrideCount, total: customizationCount } =
    React.useMemo(
      () => countThemeCustomizations({ radius, overrides, modeOverrides }),
      [radius, overrides, modeOverrides],
    );

  // Start closed to match SSR markup (store uses skipHydration), then auto-open
  // once after rehydration if persisted customizations exist.
  const userToggledRef = React.useRef(false);
  const [open, setOpen] = React.useState(false);

  React.useEffect(() => {
    if (userToggledRef.current) return;
    if (customizationCount > 0 && !open) {
      setOpen(true);
    }
  }, [customizationCount, open]);

  const handleOpenChange = React.useCallback((next: boolean) => {
    userToggledRef.current = true;
    setOpen(next);
  }, []);

  const handleColorOverride = React.useCallback(
    (cssVar: string, nextValue: string) => {
      setOverride(cssVar, nextValue, resolvedMode);
    },
    [setOverride, resolvedMode],
  );

  const handleClearOverrides = React.useCallback(() => {
    if (activeOverrideCount > 0) {
      clearOverrides(resolvedMode);
    } else {
      clearOverrides();
    }
  }, [activeOverrideCount, clearOverrides, resolvedMode]);

  const resetLabel = i18n._(msg`Reset`);

  return (
    <Disclosure open={open} onOpenChange={handleOpenChange}>
      <DisclosureTrigger
        icon={
          <span className="flex size-8 shrink-0 items-center justify-center rounded-lg border border-border/60 bg-muted/50 text-muted-foreground">
            <SlidersHorizontal className="size-4" aria-hidden="true" />
          </span>
        }
        className="cursor-pointer px-4 py-3.5 hover:bg-muted/30 transition-colors"
      >
        <div className="flex flex-wrap items-center justify-between gap-3 pr-2">
          <div className="space-y-0.5">
            <div className="flex items-center gap-2 text-sm font-medium text-foreground">
              <Trans>Color & Corner Overrides</Trans>
              {customizationCount > 0 ? (
                <Badge
                  variant="secondary"
                  className="h-4.5 px-1.5 text-[10px] font-medium tabular-nums"
                >
                  {customizationCount}
                </Badge>
              ) : null}
            </div>
            <p className="text-xs font-normal text-muted-foreground">
              <Trans>
                Fine-tune accent tokens or override the active theme&apos;s
                corner radius.
              </Trans>
            </p>
          </div>

          <div
            aria-hidden="true"
            className="hidden @sm:flex items-center gap-1.5"
          >
            {OVERRIDE_PREVIEW_SWATCHES.map((swatch) => (
              <span
                key={swatch}
                className="size-4 rounded-full border border-black/15 dark:border-white/20 shadow-xs"
                style={{ backgroundColor: swatch }}
              />
            ))}
          </div>
        </div>
      </DisclosureTrigger>

      <DisclosureContent className="border-t border-border/50 bg-muted/15 p-4 space-y-5">
        <div className="space-y-2.5">
          <div className="space-y-0.5">
            <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
              <Trans>Corner Radius</Trans>
            </h4>
            <p className="text-xs text-muted-foreground">
              <Trans>
                Use each theme&apos;s built-in geometry or override it globally.
              </Trans>
            </p>
          </div>
          <div className="grid grid-cols-2 @sm:grid-cols-5 gap-2">
            {radiusOptions.map((option) => {
              const active = radius === option.value;
              const descriptor = RADIUS_LABEL_DESCRIPTORS[option.name];
              return (
                <button
                  key={option.name}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setRadius(option.value)}
                  className={cn(
                    'flex items-center justify-center gap-2 rounded-lg border-solid [border-width:var(--control-border-width,1px)] px-3 py-2 text-xs font-medium transition-colors cursor-pointer outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50',
                    active
                      ? 'border-primary bg-primary/[0.08] text-primary [box-shadow:var(--control-shadow,none)]'
                      : 'border-border/70 bg-card/60 text-muted-foreground hover:border-border hover:text-foreground',
                  )}
                >
                  <span
                    aria-hidden="true"
                    className="size-3.5 border-t-2 border-l-2 border-current"
                    style={{
                      borderTopLeftRadius: option.value ?? 'var(--radius)',
                    }}
                  />
                  <span>{descriptor ? i18n._(descriptor) : option.name}</span>
                </button>
              );
            })}
          </div>
        </div>

        <Separator />

        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="space-y-0.5">
              <div className="flex items-center gap-2">
                <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                  <Trans>Brand & Surface Colors</Trans>
                </h4>
                <Badge
                  variant="outline"
                  className="h-4.5 px-1.5 text-[10px] font-medium"
                >
                  {resolvedMode === 'dark' ? (
                    <Trans>Dark</Trans>
                  ) : (
                    <Trans>Light</Trans>
                  )}
                </Badge>
              </div>
              <p className="text-xs text-muted-foreground">
                <Trans>
                  Override individual CSS color tokens for the active mode
                  without affecting the opposite mode.
                </Trans>
              </p>
            </div>
            {totalOverrideCount > 0 ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={handleClearOverrides}
                className="cursor-pointer h-7 text-xs text-muted-foreground hover:text-foreground"
              >
                {activeOverrideCount > 0 ? (
                  <Trans>Clear overrides</Trans>
                ) : (
                  <Trans>Clear all overrides</Trans>
                )}
              </Button>
            ) : null}
          </div>
          <div className="grid @md:grid-cols-2 gap-4">
            {baseColors.map((color) => {
              const descriptor = BASE_COLOR_LABEL_DESCRIPTORS[color.cssVar];
              const label = descriptor ? i18n._(descriptor) : color.name;
              return (
                <ColorPicker
                  key={color.cssVar}
                  label={label}
                  cssVar={color.cssVar}
                  value={activeOverrides[color.cssVar.slice(2)] || ''}
                  themeKey={themeKey}
                  onChange={handleColorOverride}
                  resetLabel={resetLabel}
                />
              );
            })}
          </div>
        </div>
      </DisclosureContent>
    </Disclosure>
  );
});

const ImportCssRow = React.memo(function ImportCssRow({
  onOpen,
}: {
  onOpen: () => void;
}) {
  const isImportedActive = useThemeSettings(
    (state) => state.base === 'imported' && state.importedTheme !== null,
  );

  return (
    <button
      type="button"
      onClick={onOpen}
      className="flex w-full items-center gap-3 px-4 py-3.5 text-left transition-colors hover:bg-muted/30 cursor-pointer outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
    >
      <span className="flex size-8 shrink-0 items-center justify-center rounded-lg border border-border/60 bg-muted/50 text-muted-foreground">
        <Code2 className="size-4" aria-hidden="true" />
      </span>
      <div className="flex-1 min-w-0 space-y-0.5">
        <div className="flex items-center gap-2 text-sm font-medium text-foreground">
          <Trans>Advanced · Import Custom CSS</Trans>
          {isImportedActive ? (
            <Badge
              variant="outline"
              className="h-4.5 border-primary/30 bg-primary/10 px-1.5 text-[10px] text-primary"
            >
              <Trans>Active</Trans>
            </Badge>
          ) : null}
        </div>
        <p className="text-xs text-muted-foreground">
          <Trans>
            Paste shadcn/ui or tweakcn CSS variables for light and dark modes.
          </Trans>
        </p>
      </div>
      <ChevronRight
        className="size-4 shrink-0 text-muted-foreground"
        aria-hidden="true"
      />
    </button>
  );
});

function ConfigTheme() {
  const [importModalOpen, setImportModalOpen] = React.useState(false);
  const setImportedTheme = useThemeSettings((state) => state.setImportedTheme);

  const handleOpenImport = React.useCallback(() => {
    setImportModalOpen(true);
  }, []);

  const handleImport = React.useCallback(
    (themeData: ImportedTheme) => {
      setImportedTheme(themeData);
    },
    [setImportedTheme],
  );

  return (
    <>
      <div className="max-w-5xl mx-auto space-y-6">
        <SettingsCard
          title={<Trans>Appearance</Trans>}
          description={
            <Trans>
              Pick a theme style, switch light or dark mode, or tune accent
              colors.
            </Trans>
          }
          icon={Palette}
          tone="hero"
          badge={<AppearanceActiveBadge />}
          action={<AppearanceHeaderActions />}
        >
          <div className="space-y-5">
            <ThemeGallerySection />

            <Separator />

            <div className="divide-y divide-border/50 rounded-xl border-solid [border-width:var(--control-border-width,1px)] border-border/70 bg-card/45 overflow-hidden">
              <ThemeOverridesPanel />
              <ImportCssRow onOpen={handleOpenImport} />
            </div>
          </div>
        </SettingsCard>

        <LanguageSettingsCard />
      </div>

      {importModalOpen ? (
        <ImportModal
          open={importModalOpen}
          onOpenChange={setImportModalOpen}
          onImport={handleImport}
        />
      ) : null}
    </>
  );
}
