import type { ComponentProps, ReactNode } from 'react';
import { CircleHelp, type LucideIcon } from 'lucide-react';

import { StatusInfoTooltip } from '@/components/shared/status-info-tooltip';
import { FormLabel } from '@/components/ui/form';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';

/**
 * Shared field vocabulary used across configuration pages: accented section rules,
 * clean labels with optional leading icons, and tall rounded inputs/selects.
 */

/**
 * Accent for a settings group.
 *
 * `theme` follows the active theme's primary colour and is the default for new surfaces. The
 * fixed hues exist because the per-platform pages use them to tell their sections apart.
 */
type ConfigAccent = 'theme' | 'indigo' | 'emerald' | 'sky';

const ACCENT_TEXT: Record<ConfigAccent, string> = {
  theme: 'text-primary',
  indigo: 'text-indigo-500',
  emerald: 'text-emerald-500',
  sky: 'text-sky-500',
};

/**
 * Class for a `SelectTrigger` so selects line up with text inputs across config pages.
 *
 * `w-full` is load-bearing: the shadcn base is `w-fit`, so a trigger with an empty value would
 * otherwise collapse to just its chevron. `h-10` matches `CONFIG_INPUT`.
 */
export const CONFIG_SELECT_TRIGGER =
  'w-full h-10 bg-background/80 rounded-lg border-border/70 shadow-none focus:bg-background transition-colors';

/** Class for a `SelectContent` dropdown panel. */
export const CONFIG_SELECT_CONTENT = 'rounded-xl border-border/60 shadow-xl';

/** Class for an `Input` so text fields line up with the selects. */
export const CONFIG_INPUT =
  'bg-background/80 h-10 rounded-lg border-border/70 shadow-none focus:bg-background transition-colors';

/** Class for a `FormDescription` under a config field. */
export const CONFIG_DESCRIPTION =
  'text-xs leading-relaxed text-muted-foreground';

/**
 * The "what does this do?" hint beside a field label.
 *
 * Wraps the Tooltip / TooltipContent / StatusInfoTooltip stack so configuration cards don't
 * each spell it out.
 */
export function FieldInfo({
  icon,
  title,
  theme = 'blue',
  children,
}: {
  icon: ReactNode;
  title: ReactNode;
  theme?: ComponentProps<typeof StatusInfoTooltip>['theme'];
  children: ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <CircleHelp className="h-3.5 w-3.5 cursor-help text-muted-foreground/40 transition-colors hover:text-muted-foreground" />
      </TooltipTrigger>
      {/* `TooltipContent` defaults to `bg-foreground text-background` for short label tips.
          These are full info panels with their own themed header, so they and their arrow
          take the normal surface colours instead of the inverted ones. */}
      <TooltipContent
        className="overflow-hidden border border-border/50 bg-popover p-0 text-popover-foreground shadow-xl"
        arrowClassName="bg-popover fill-popover"
      >
        <StatusInfoTooltip icon={icon} title={title} theme={theme}>
          <p className="text-xs leading-relaxed text-muted-foreground">
            {children}
          </p>
        </StatusInfoTooltip>
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * Accented rule introducing a group of related settings.
 *
 * `description` sits under the title inside the rule; `action` (e.g. an add button) is pinned to
 * the right end of it.
 */
export function ConfigSectionHeading({
  icon: Icon,
  accent = 'theme',
  description,
  action,
  children,
}: {
  icon: LucideIcon;
  accent?: ConfigAccent;
  description?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center gap-x-2.5 gap-y-2 border-b border-border/50 pb-2.5">
      <Icon className={cn('h-4 w-4 shrink-0', ACCENT_TEXT[accent])} />
      {/* With an action, a narrow card wraps the action under the title instead of squeezing
          the title into a sliver beside it. */}
      <div className={cn('min-w-0 flex-1 space-y-1', action && 'basis-56')}>
        <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
          {children}
        </h4>
        {description && (
          <p className="text-xs text-muted-foreground">{description}</p>
        )}
      </div>
      {action && <div className="ml-auto shrink-0">{action}</div>}
    </div>
  );
}

const LABEL_CLASS = 'font-medium text-foreground/90';

/** `sm` is for labels nested inside an already-labelled group, where the default reads too heavy. */
const LABEL_SIZE = {
  default: 'text-[13px] leading-snug',
  sm: 'text-xs text-muted-foreground',
} as const;

/**
 * Field label with an optional leading icon.
 *
 * Pass `plain` for read-only rows that sit outside a `FormField`, where `FormLabel` has no field
 * context to bind to.
 */
export function ConfigFieldLabel({
  icon: Icon,
  accent = 'theme',
  plain = false,
  size = 'default',
  className,
  children,
}: {
  icon?: LucideIcon;
  accent?: ConfigAccent;
  plain?: boolean;
  size?: keyof typeof LABEL_SIZE;
  className?: string;
  children: ReactNode;
}) {
  const labelClass = cn(LABEL_CLASS, LABEL_SIZE[size]);

  return (
    <div className={cn('flex items-center gap-2', className)}>
      {Icon && (
        <Icon
          className={cn('h-3.5 w-3.5 shrink-0', ACCENT_TEXT[accent])}
          aria-hidden="true"
        />
      )}
      {plain ? (
        <span className={cn('inline-flex items-center gap-2', labelClass)}>
          {children}
        </span>
      ) : (
        <FormLabel className={labelClass}>{children}</FormLabel>
      )}
    </div>
  );
}
