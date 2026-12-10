import type { ElementType, ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { ArrowLeft, Loader2, Save } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardTitle,
} from '@/components/ui/card';
import { cn } from '@/lib/utils';

export type SettingsCardHeroAccent =
  | 'primary'
  | 'warning'
  | 'destructive'
  | 'none';

const HERO_ACCENT_WASH: Record<SettingsCardHeroAccent, string> = {
  primary:
    'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,var(--primary)_9%,transparent),transparent_62%)]',
  warning:
    'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,#f59e0b_10%,transparent),transparent_62%)]',
  destructive:
    'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,var(--destructive)_10%,transparent),transparent_62%)]',
  none: '',
};

/** Default radial wash for hero headers and their matching skeletons. */
export const SETTINGS_HERO_WASH_CLASS = HERO_ACCENT_WASH.primary;

/** Shared classes for a tab strip docked inside a hero `SettingsCard`'s `footer`. */
export const SETTINGS_DOCKED_TABS_FOOTER_CLASS =
  'px-3 py-2 sm:px-4 bg-muted/20';

export const SETTINGS_DOCKED_TABS_LIST_CLASS =
  'h-auto border-none bg-transparent p-0 gap-1 flex w-full overflow-x-auto no-scrollbar justify-start scroll-smooth';

/** Leaves active shadow to `TabsTrigger`'s `--control-shadow` token so every theme renders its own depth. */
export const SETTINGS_DOCKED_TAB_TRIGGER_CLASS =
  'flex-none gap-2 px-3 py-2 h-9 rounded-lg text-xs sm:text-[13px] font-medium text-muted-foreground hover:text-foreground transition-all shrink-0 cursor-pointer data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:border-border/60';

export interface SettingsCardProps {
  title: ReactNode;
  description?: ReactNode;
  icon: ElementType;
  iconColor?: string;
  iconBgColor?: string;
  tone?: 'default' | 'hero';
  /** Radial header tint when `tone="hero"`; defaults to `'primary'`. */
  heroAccent?: SettingsCardHeroAccent;
  badge?: ReactNode;
  footer?: ReactNode;
  children?: ReactNode;
  /** Removes default `CardContent` padding for full-bleed banded bodies (dividers, strips, timelines). */
  flush?: boolean;
  className?: string;
  contentClassName?: string;
  action?: ReactNode;
}

export function SettingsCard({
  title,
  description,
  icon: Icon,
  iconColor = 'text-primary',
  iconBgColor,
  tone = 'default',
  heroAccent = 'primary',
  badge,
  footer,
  children,
  flush = false,
  className,
  contentClassName,
  action,
}: SettingsCardProps) {
  const hasBody =
    children !== undefined &&
    children !== null &&
    children !== false &&
    children !== '';

  return (
    <Card className={cn('@container overflow-hidden py-0 gap-0', className)}>
      <div
        className={cn(
          'px-5 py-4 sm:px-6 flex flex-col @lg:flex-row @lg:items-center justify-between gap-3.5',
          hasBody &&
            'border-solid [border-bottom-width:var(--card-border-width,1px)] border-border/60',
          tone === 'hero' && HERO_ACCENT_WASH[heroAccent],
        )}
      >
        <div className="flex items-start @sm:items-center gap-3.5 min-w-0">
          <div
            className={cn(
              'h-10 w-10 rounded-lg border-solid [border-width:var(--control-border-width,1px)] flex items-center justify-center shrink-0',
              iconBgColor
                ? cn('border-border/60', iconBgColor)
                : 'border-primary/25 bg-primary/10',
            )}
          >
            <Icon className={cn('w-5 h-5', iconColor)} aria-hidden="true" />
          </div>
          <div className="min-w-0 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle className="min-w-0 break-words text-base font-semibold tracking-tight leading-snug">
                {title}
              </CardTitle>
              {badge}
            </div>
            {description && (
              <CardDescription className="text-xs text-muted-foreground leading-relaxed">
                {description}
              </CardDescription>
            )}
          </div>
        </div>
        {action && <div className="shrink-0">{action}</div>}
      </div>
      {/* Establishes the container context the cards' `@md:`/`@2xl:` field grids query. The page
          lays these out one or two per row, so field columns have to respond to the card's own
          width rather than the viewport's. */}
      {hasBody && (
        <CardContent
          className={cn(
            '@container',
            flush ? 'p-0' : 'px-5 py-5 sm:px-6',
            contentClassName,
          )}
        >
          {children}
        </CardContent>
      )}
      {footer && (
        <div className="border-solid [border-top-width:var(--card-border-width,1px)] border-border/60">
          {footer}
        </div>
      )}
    </Card>
  );
}

/** Monospace item-count badge used in `SettingsCard`'s `badge` slot. */
export function SettingsCountBadge({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <Badge
      variant="secondary"
      className={cn('text-xs font-mono h-5 px-2 tabular-nums', className)}
    >
      {children}
    </Badge>
  );
}

/** Truncated monospace identifier badge for detail/editor hero headers. */
export function SettingsIdBadge({ id }: { id: string }) {
  return (
    <Badge
      variant="secondary"
      className="font-mono text-[11px] h-5 max-w-[180px] truncate"
      title={id}
    >
      {id}
    </Badge>
  );
}

type SettingsEditorActionsProps = (
  | {
      /** Destination for link-based back navigation. */
      backTo: '/config/engines';
      onBack?: never;
    }
  | {
      backTo?: never;
      /** Imperative back handler (e.g. `useGoBack`). */
      onBack: () => void;
    }
) & {
  isSaving: boolean;
  /** Submit button label when idle; defaults to "Save Changes". */
  submitLabel?: ReactNode;
};

/** Shared Back + Save/Create action bar for settings detail/editor hero cards. */
export function SettingsEditorActions({
  backTo,
  onBack,
  isSaving,
  submitLabel,
}: SettingsEditorActionsProps) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      {backTo ? (
        <Button asChild variant="outline" size="sm" className="h-9 gap-1.5">
          <Link to={backTo}>
            <ArrowLeft className="h-4 w-4" aria-hidden="true" />
            <Trans>Back</Trans>
          </Link>
        </Button>
      ) : (
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={onBack}
          className="h-9 gap-1.5"
        >
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          <Trans>Back</Trans>
        </Button>
      )}
      <Button
        type="submit"
        size="sm"
        disabled={isSaving}
        className="h-9 gap-2 px-4 font-semibold"
      >
        {isSaving ? (
          <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
        ) : (
          <Save className="h-4 w-4" aria-hidden="true" />
        )}
        {isSaving ? (
          <Trans>Saving...</Trans>
        ) : (
          (submitLabel ?? <Trans>Save Changes</Trans>)
        )}
      </Button>
    </div>
  );
}
