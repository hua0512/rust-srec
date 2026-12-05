import React from 'react';
import { createLazyFileRoute } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  Layout,
  Palette,
  Settings,
  Upload,
  RotateCcw,
  Monitor,
  Moon,
  Sun,
} from 'lucide-react';

import { ColorPicker } from '@/components/color-picker';
import { LanguageSettingsCard } from '@/components/config/appearance/language-settings-card';
import { SettingsCard } from '@/components/config/settings-card';
import { ImportModal } from '@/components/layout/themes/import-modal';
import { ThemePresetPicker } from '@/components/layout/themes/theme-preset-picker';
import { useTheme } from '@/components/providers/theme-provider';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Separator } from '@/components/ui/separator';
import { useSidebar } from '@/components/ui/sidebar';
import { baseColors, radiusOptions } from '@/config/theme-customizer-constants';
import { colorThemes } from '@/config/theme-data';
import { useSidebarConfig } from '@/contexts/sidebar-context';
import { useCircularTransition } from '@/hooks/use-circular-transition';
import { cn } from '@/lib/utils';
import { useThemeSettings } from '@/store/theme-settings';
import type { ImportedTheme } from '@/types/theme-customizer';
import { useShallow } from 'zustand/react/shallow';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/theme')({
  component: ConfigTheme,
});

function optionTileClass(active: boolean, className?: string) {
  return cn(
    'rounded-xl border p-3.5 cursor-pointer transition-colors hover:bg-muted/40 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50',
    active
      ? 'border-primary bg-primary/[0.06] text-foreground'
      : 'border-border/60 bg-background/50 text-muted-foreground',
    className,
  );
}

function ConfigTheme() {
  const { i18n } = useLingui();
  const { mode, resolvedMode } = useTheme();
  const { setModeWithReveal } = useCircularTransition();
  const { config: sidebarConfig, updateConfig: updateSidebarConfig } =
    useSidebarConfig();
  const { toggleSidebar, state: sidebarState, isMobile } = useSidebar();
  const themeSettings = useThemeSettings(
    useShallow((state) => ({
      base: state.base,
      preset: state.preset,
      radius: state.radius,
      overrides: state.overrides,
      importedTheme: state.importedTheme,
      setPreset: state.setPreset,
      setRadius: state.setRadius,
      setOverride: state.setOverride,
      setImportedTheme: state.setImportedTheme,
      reset: state.reset,
    })),
  );

  const [importModalOpen, setImportModalOpen] = React.useState(false);

  // What a brand variable computes to depends on the active preset (or the
  // imported theme), on which of the light/dark blocks applies, and on the
  // overrides, since an imported theme may define one variable in terms of
  // another. The color pickers re-read the document whenever this changes.
  const importedThemeId = React.useMemo(
    () =>
      themeSettings.importedTheme
        ? JSON.stringify(themeSettings.importedTheme)
        : 'none',
    [themeSettings.importedTheme],
  );
  const overridesId = React.useMemo(
    () => JSON.stringify(themeSettings.overrides),
    [themeSettings.overrides],
  );
  const themeKey = `${themeSettings.base}:${themeSettings.preset}:${importedThemeId}:${resolvedMode}:${overridesId}`;

  const handleReset = () => {
    themeSettings.reset();

    updateSidebarConfig({
      variant: 'sidebar',
      collapsible: 'icon',
      side: 'left',
    });
  };

  const handleImport = (themeData: ImportedTheme) => {
    themeSettings.setImportedTheme(themeData);
  };

  return (
    <>
      {/* The preview sits beside the form only when the content area is wide
          enough beside the app sidebar. */}
      <div className="@container">
        <div className="space-y-6 @4xl:grid @4xl:grid-cols-[minmax(0,1fr)_320px] @6xl:grid-cols-[minmax(0,1fr)_360px] @4xl:gap-6 items-start">
          <div className="space-y-6 min-w-0">
            <SettingsCard
              title={<Trans>Appearance</Trans>}
              description={
                <Trans>
                  Customize theme mode, color preset, brand accents, and corner
                  radius.
                </Trans>
              }
              icon={Palette}
              tone="hero"
              action={
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={handleReset}
                  className="cursor-pointer gap-1.5"
                >
                  <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                  <Trans>Reset</Trans>
                </Button>
              }
            >
              <div className="space-y-6">
                <section className="space-y-3">
                  <div className="space-y-0.5">
                    <h3 className="text-sm font-semibold">
                      <Trans>Theme Mode</Trans>
                    </h3>
                    <p className="text-xs text-muted-foreground">
                      <Trans>Select your preferred color scheme.</Trans>
                    </p>
                  </div>
                  <div className="grid grid-cols-3 gap-3">
                    {[
                      {
                        value: 'light',
                        icon: Sun,
                        label: <Trans>Light</Trans>,
                      },
                      { value: 'dark', icon: Moon, label: <Trans>Dark</Trans> },
                      {
                        value: 'system',
                        icon: Monitor,
                        label: <Trans>System</Trans>,
                      },
                    ].map(({ value, icon: Icon, label }) => (
                      <button
                        key={value}
                        type="button"
                        aria-pressed={mode === value}
                        onClick={(event) => {
                          if (mode === value) return;
                          setModeWithReveal(
                            value as 'light' | 'dark' | 'system',
                            event,
                          );
                        }}
                        className={optionTileClass(
                          mode === value,
                          'flex flex-col items-center justify-between',
                        )}
                      >
                        <Icon
                          className={cn(
                            'w-5 h-5 mb-2',
                            mode === value
                              ? 'text-primary'
                              : 'text-muted-foreground',
                          )}
                          aria-hidden="true"
                        />
                        <span className="text-xs font-medium">{label}</span>
                      </button>
                    ))}
                  </div>
                </section>

                <Separator />

                <section className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="space-y-0.5">
                      <h3 className="text-sm font-semibold">
                        <Trans>Theme Preset</Trans>
                      </h3>
                      <p className="text-xs text-muted-foreground">
                        <Trans>
                          Pick a preset theme or import a custom one.
                        </Trans>
                      </p>
                    </div>
                    <div className="flex items-center gap-2">
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => setImportModalOpen(true)}
                        className="cursor-pointer gap-1.5"
                      >
                        <Upload className="h-3.5 w-3.5" aria-hidden="true" />
                        <Trans>Import</Trans>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => {
                          const randomTheme =
                            colorThemes[
                              Math.floor(Math.random() * colorThemes.length)
                            ];
                          themeSettings.setImportedTheme(null);
                          themeSettings.setPreset(randomTheme.value);
                        }}
                        className="cursor-pointer gap-1.5"
                      >
                        <Settings className="h-3.5 w-3.5" aria-hidden="true" />
                        <Trans>Random</Trans>
                      </Button>
                    </div>
                  </div>

                  <div className="rounded-xl border border-border/60 bg-muted/20 p-3.5">
                    <ThemePresetPicker
                      themes={colorThemes}
                      value={
                        themeSettings.base === 'preset'
                          ? themeSettings.preset
                          : null
                      }
                      onValueChange={(value) => {
                        themeSettings.setImportedTheme(null);
                        themeSettings.setPreset(value);
                      }}
                    />
                  </div>

                  {themeSettings.base === 'imported' &&
                  themeSettings.importedTheme ? (
                    <div className="flex items-center justify-between rounded-lg border border-border/60 bg-muted/30 px-3 py-2">
                      <p className="text-xs text-muted-foreground">
                        <Trans>Custom imported theme is active.</Trans>
                      </p>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        onClick={() => {
                          themeSettings.setImportedTheme(null);
                        }}
                        className="cursor-pointer h-7 text-xs"
                      >
                        <Trans>Clear</Trans>
                      </Button>
                    </div>
                  ) : null}
                </section>

                <Separator />

                <section className="space-y-3">
                  <div className="space-y-0.5">
                    <h3 className="text-sm font-semibold">
                      <Trans>Brand Colors</Trans>
                    </h3>
                    <p className="text-xs text-muted-foreground">
                      <Trans>Fine tune brand and surface colors.</Trans>
                    </p>
                  </div>
                  <div className="grid @md:grid-cols-2 gap-4">
                    {baseColors.map((color) => (
                      <ColorPicker
                        key={color.cssVar}
                        label={color.name}
                        cssVar={color.cssVar}
                        value={
                          themeSettings.overrides[color.cssVar.slice(2)] || ''
                        }
                        themeKey={themeKey}
                        onChange={themeSettings.setOverride}
                      />
                    ))}
                  </div>
                </section>

                <Separator />

                <section className="space-y-3">
                  <div className="space-y-0.5">
                    <h3 className="text-sm font-semibold">
                      <Trans>Border Radius</Trans>
                    </h3>
                    <p className="text-xs text-muted-foreground">
                      <Trans>Adjust the roundness of UI elements.</Trans>
                    </p>
                  </div>
                  <div className="grid grid-cols-3 @md:grid-cols-6 gap-2">
                    {radiusOptions.map((option) => (
                      <button
                        key={option.value}
                        type="button"
                        aria-pressed={themeSettings.radius === option.value}
                        className={cn(
                          'relative cursor-pointer rounded-lg p-2.5 border transition-colors outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50',
                          themeSettings.radius === option.value
                            ? 'border-primary bg-primary/[0.06] text-primary'
                            : 'border-border/60 text-muted-foreground hover:border-border hover:text-foreground',
                        )}
                        onClick={() => {
                          themeSettings.setRadius(option.value);
                        }}
                      >
                        <span
                          aria-hidden="true"
                          className="mx-auto mb-1.5 block size-4 border-t-2 border-l-2 border-current"
                          style={{ borderTopLeftRadius: option.value }}
                        />
                        <span className="block text-center text-xs font-medium">
                          {option.name}
                        </span>
                      </button>
                    ))}
                  </div>
                </section>
              </div>
            </SettingsCard>

            <LanguageSettingsCard />

            <SettingsCard
              title={<Trans>Sidebar Layout</Trans>}
              description={<Trans>Adjust sidebar style and behavior.</Trans>}
              icon={Layout}
            >
              <div className="space-y-5">
                <div className="space-y-2.5">
                  <Label className="text-[13px] font-medium text-foreground/90">
                    <Trans>Variant</Trans>
                  </Label>
                  <div className="grid grid-cols-3 gap-3">
                    {['sidebar', 'floating', 'inset'].map((value) => (
                      <button
                        key={value}
                        type="button"
                        aria-pressed={sidebarConfig.variant === value}
                        onClick={() =>
                          updateSidebarConfig({
                            variant: value as 'sidebar' | 'floating' | 'inset',
                          })
                        }
                        className={optionTileClass(
                          sidebarConfig.variant === value,
                          'text-center',
                        )}
                      >
                        <span className="text-xs font-medium capitalize">
                          {value === 'sidebar' ? (
                            <Trans>Default</Trans>
                          ) : value === 'floating' ? (
                            <Trans>Floating</Trans>
                          ) : (
                            <Trans>Inset</Trans>
                          )}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>

                <Separator />

                <div className="space-y-2.5">
                  <Label className="text-[13px] font-medium text-foreground/90">
                    <Trans>Collapsible</Trans>
                  </Label>
                  <div className="grid grid-cols-3 gap-3">
                    {[
                      {
                        value: 'offcanvas',
                        label: <Trans>Off Canvas</Trans>,
                      },
                      { value: 'icon', label: <Trans>Icon</Trans> },
                      { value: 'none', label: <Trans>None</Trans> },
                    ].map((option) => (
                      <button
                        key={option.value}
                        type="button"
                        aria-pressed={
                          sidebarConfig.collapsible === option.value
                        }
                        onClick={() => {
                          updateSidebarConfig({
                            collapsible: option.value as
                              | 'offcanvas'
                              | 'icon'
                              | 'none',
                          });
                          if (
                            option.value === 'icon' &&
                            !isMobile &&
                            sidebarState === 'expanded'
                          ) {
                            toggleSidebar();
                          }
                        }}
                        className={optionTileClass(
                          sidebarConfig.collapsible === option.value,
                          'text-center',
                        )}
                      >
                        <span className="text-xs font-medium">
                          {option.label}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>

                <Separator />

                <div className="space-y-2.5">
                  <Label className="text-[13px] font-medium text-foreground/90">
                    <Trans>Position</Trans>
                  </Label>
                  <div className="grid grid-cols-2 gap-3">
                    {[
                      { value: 'left', label: <Trans>Left</Trans> },
                      { value: 'right', label: <Trans>Right</Trans> },
                    ].map((option) => (
                      <button
                        key={option.value}
                        type="button"
                        aria-pressed={sidebarConfig.side === option.value}
                        onClick={() =>
                          updateSidebarConfig({
                            side: option.value as 'left' | 'right',
                          })
                        }
                        className={optionTileClass(
                          sidebarConfig.side === option.value,
                          'text-center',
                        )}
                      >
                        <span className="text-xs font-medium">
                          {option.label}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            </SettingsCard>
          </div>

          <div className="hidden @4xl:block sticky top-20 space-y-3">
            <h2 className="text-xs font-semibold text-muted-foreground uppercase tracking-wider px-1">
              <Trans>Live Preview</Trans>
            </h2>
            <ThemePreview i18n={i18n} />
          </div>
        </div>
      </div>

      <ImportModal
        open={importModalOpen}
        onOpenChange={setImportModalOpen}
        onImport={handleImport}
      />
    </>
  );
}

function ThemePreview({
  i18n,
}: {
  i18n: ReturnType<typeof useLingui>['i18n'];
}) {
  return (
    <Card className="overflow-hidden border-border/60 py-0 gap-0">
      <div className="border-b border-border/50 bg-muted/30 px-4 py-3 flex items-center gap-2">
        <div className="flex gap-1.5">
          <div className="w-2.5 h-2.5 rounded-full bg-red-500/50" />
          <div className="w-2.5 h-2.5 rounded-full bg-amber-500/50" />
          <div className="w-2.5 h-2.5 rounded-full bg-emerald-500/50" />
        </div>
        <div className="ml-3 h-5 w-full max-w-[200px] rounded-md bg-background/60 text-[10px] flex items-center px-2.5 text-muted-foreground font-mono">
          dashboard.rust-srec.local
        </div>
      </div>
      <div className="p-5 space-y-5">
        <div className="grid grid-cols-2 gap-3">
          <Card surface="solid" className="p-3.5 gap-2.5">
            <div className="space-y-0.5">
              <div className="text-xs text-muted-foreground">
                <Trans>Status</Trans>
              </div>
              <div className="text-xl font-bold">
                <Trans>OK</Trans>
              </div>
            </div>
            <Button size="sm" className="w-full">
              <Trans>Primary</Trans>
            </Button>
          </Card>
          <Card surface="solid" className="p-3.5 gap-2.5">
            <div className="space-y-0.5">
              <div className="text-xs text-muted-foreground">
                <Trans>Action</Trans>
              </div>
              <div className="text-xl font-bold">
                <Trans>Run</Trans>
              </div>
            </div>
            <Button size="sm" variant="secondary" className="w-full">
              <Trans>Secondary</Trans>
            </Button>
          </Card>
        </div>

        <div className="space-y-1.5">
          <Label
            htmlFor="theme-preview-input"
            className="text-xs text-muted-foreground"
          >
            <Trans>Input</Trans>
          </Label>
          <Input
            id="theme-preview-input"
            placeholder={i18n._(msg`Type something...`)}
          />
        </div>

        <div className="flex gap-2">
          <Button className="flex-1">
            <Trans>Primary Action</Trans>
          </Button>
          <Button variant="secondary" className="flex-1">
            <Trans>Secondary</Trans>
          </Button>
        </div>
      </div>
    </Card>
  );
}
