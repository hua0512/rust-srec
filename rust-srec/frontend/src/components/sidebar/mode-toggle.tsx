import * as React from 'react';
import { Link } from '@tanstack/react-router';
import {
  ArrowRight,
  Check,
  Monitor,
  Moon,
  Palette,
  RotateCcw,
  Sun,
} from 'lucide-react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { useShallow } from 'zustand/react/shallow';

import { useTheme } from '@/components/providers/theme-provider';
import { Button } from '@/components/ui/button';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import { Separator } from '@/components/ui/separator';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import {
  colorThemes,
  QUICK_THEME_IDS,
  resolveActivePresetId,
  themeById,
} from '@/config/theme-data';
import { useCircularTransition } from '@/hooks/use-circular-transition';
import type { Mode } from '@/lib/theme-config';
import { cn } from '@/lib/utils';
import {
  countThemeCustomizations,
  useThemeSettings,
} from '@/store/theme-settings';

const QUICK_THEMES = QUICK_THEME_IDS.map((id) => themeById[id]).filter(
  (theme): theme is NonNullable<typeof theme> => Boolean(theme),
);

const totalThemes = colorThemes.length;

const MODE_OPTIONS: ReadonlyArray<{
  value: Mode;
  icon: React.ComponentType<{ className?: string }>;
  label: React.ReactNode;
}> = [
  { value: 'light', icon: Sun, label: <Trans>Light</Trans> },
  { value: 'dark', icon: Moon, label: <Trans>Dark</Trans> },
  { value: 'system', icon: Monitor, label: <Trans>System</Trans> },
];

/**
 * Mounted only while the popover is open so the header trigger keeps zero
 * extra theme-store subscriptions during normal dashboard activity.
 */
function ModeTogglePopoverBody({
  showSettingsLink,
  onClose,
}: {
  showSettingsLink: boolean;
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const { mode, resolvedMode } = useTheme();
  const { setModeWithReveal } = useCircularTransition();
  const {
    base,
    preset,
    radius,
    overrides,
    modeOverrides,
    setPreset,
    clearCustomizations,
  } = useThemeSettings(
    useShallow((state) => ({
      base: state.base,
      preset: state.preset,
      radius: state.radius,
      overrides: state.overrides,
      modeOverrides: state.modeOverrides,
      setPreset: state.setPreset,
      clearCustomizations: state.clearCustomizations,
    })),
  );

  const effectivePreset = resolveActivePresetId(preset);
  const { total: customizationCount } = countThemeCustomizations({
    radius,
    overrides,
    modeOverrides,
  });

  return (
    <>
      <div
        role="group"
        aria-label={i18n._(msg`Theme mode`)}
        className="grid grid-cols-3 gap-1 rounded-lg border-solid [border-width:var(--control-border-width,1px)] border-border/60 bg-muted/60 p-1"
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
                'inline-flex items-center justify-center gap-1.5 rounded-md px-2 py-1.5 text-xs font-medium transition-all cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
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

      <div className="space-y-1.5">
        <div className="px-0.5 text-[11px] font-medium text-muted-foreground">
          <Trans>Quick Themes</Trans>
        </div>
        <div className="grid grid-cols-2 gap-1.5">
          {QUICK_THEMES.map((theme) => {
            const selected =
              base === 'preset' && effectivePreset === theme.value;
            const vars = theme.preset.styles[resolvedMode];
            const bg = vars.background ?? '#111111';
            const primary = vars.primary ?? '#f97316';
            const accent = vars['chart-2'] ?? vars.secondary ?? primary;

            return (
              <button
                key={theme.value}
                type="button"
                aria-pressed={selected}
                onClick={() => setPreset(theme.value)}
                className={cn(
                  'flex items-center gap-2 rounded-lg border-solid [border-width:var(--control-border-width,1px)] px-2 py-1.5 text-left transition-colors cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
                  selected
                    ? 'border-primary bg-primary/[0.08] text-foreground [box-shadow:var(--control-shadow,none)]'
                    : 'border-border/60 bg-background/50 text-muted-foreground hover:border-border hover:bg-muted/40 hover:text-foreground',
                )}
              >
                <span
                  aria-hidden="true"
                  className="relative flex size-5 shrink-0 overflow-hidden rounded-md border border-black/15 dark:border-white/20"
                  style={{ backgroundColor: bg }}
                >
                  <span
                    className="h-full w-1/2"
                    style={{ backgroundColor: bg }}
                  />
                  <span
                    className="h-full w-1/4"
                    style={{ backgroundColor: accent }}
                  />
                  <span
                    className="h-full w-1/4"
                    style={{ backgroundColor: primary }}
                  />
                </span>
                <span className="flex-1 truncate text-xs font-medium">
                  {theme.name}
                </span>
                {selected ? (
                  <Check
                    className="size-3.5 shrink-0 text-primary"
                    aria-hidden="true"
                  />
                ) : null}
              </button>
            );
          })}
        </div>
      </div>

      {customizationCount > 0 ? (
        <div className="flex items-center justify-between gap-2 rounded-lg border border-primary/25 bg-primary/[0.06] px-2.5 py-1.5 text-[11px]">
          <span className="text-foreground/85 truncate">
            <Trans>Custom overrides active ({customizationCount})</Trans>
          </span>
          <button
            type="button"
            onClick={clearCustomizations}
            className="inline-flex shrink-0 items-center gap-1 font-medium text-primary hover:underline cursor-pointer"
          >
            <RotateCcw className="size-3" aria-hidden="true" />
            <Trans>Clear</Trans>
          </button>
        </div>
      ) : null}

      {showSettingsLink ? (
        <>
          <Separator />
          <Link
            to="/config/theme"
            onClick={onClose}
            className="flex items-center justify-between rounded-lg px-2 py-1.5 text-xs font-medium text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
          >
            <span className="inline-flex items-center gap-1.5">
              <Palette className="size-3.5 text-primary" aria-hidden="true" />
              <Trans>All {totalThemes} themes & colors</Trans>
            </span>
            <ArrowRight className="size-3.5" aria-hidden="true" />
          </Link>
        </>
      ) : null}
    </>
  );
}

interface ModeToggleProps {
  /** Show footer link to the full Appearance settings page. Disable on unauthenticated auth pages. */
  showSettingsLink?: boolean;
}

export const ModeToggle = React.memo(function ModeToggle({
  showSettingsLink = true,
}: ModeToggleProps) {
  const [open, setOpen] = React.useState(false);
  const handleClose = React.useCallback(() => setOpen(false), []);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip delayDuration={100}>
        <TooltipTrigger asChild>
          <PopoverTrigger asChild>
            <Button
              className="rounded-(--icon-btn-radius,9999px) w-8 h-8 cursor-pointer"
              variant="outline"
              size="icon"
            >
              <Sun className="w-[1.2rem] h-[1.2rem] rotate-90 scale-95 opacity-0 transition-all ease-in-out duration-500 dark:rotate-0 dark:scale-100 dark:opacity-100" />
              <Moon className="absolute w-[1.2rem] h-[1.2rem] rotate-0 scale-100 opacity-100 transition-all ease-in-out duration-500 dark:-rotate-90 dark:scale-95 dark:opacity-0" />
              <span className="sr-only">
                <Trans>Switch Theme</Trans>
              </span>
            </Button>
          </PopoverTrigger>
        </TooltipTrigger>
        <TooltipContent side="bottom">
          <Trans>Switch Theme</Trans>
        </TooltipContent>
      </Tooltip>

      <PopoverContent align="end" className="w-76 p-3 space-y-3">
        <ModeTogglePopoverBody
          showSettingsLink={showSettingsLink}
          onClose={handleClose}
        />
      </PopoverContent>
    </Popover>
  );
});
