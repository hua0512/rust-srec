import type { ComponentProps, ElementType, ReactNode } from 'react';
import { MoreHorizontal } from 'lucide-react';
import { Trans } from '@lingui/react/macro';

import { Button } from '@/components/ui/button';
import {
  Card,
  CardFooter,
  CardHeader,
  CardTitle,
  type CardGlowAccent,
} from '@/components/ui/card';
import { cn } from '@/lib/utils';

interface DecoratedCardProps extends Omit<
  ComponentProps<typeof Card>,
  'hover' | 'glow'
> {
  accent?: CardGlowAccent;
  hover?: 'lift' | 'interactive';
}

/** Full-height grid card with unified surface, hover elevation, and corner glow. */
export function DecoratedCard({
  accent = 'primary',
  hover = 'lift',
  className,
  children,
  ...props
}: DecoratedCardProps) {
  return (
    <Card
      hover={hover}
      glow={accent}
      className={cn('group h-full', className)}
      {...props}
    >
      {children}
    </Card>
  );
}

interface CardIconTileProps {
  icon: ElementType;
  /** Tile colours, usually `bg-*` and `text-*`; the icon inherits the text colour. */
  className?: string;
  iconClassName?: string;
}

export function CardIconTile({
  icon: Icon,
  className,
  iconClassName,
}: CardIconTileProps) {
  return (
    <div
      className={cn(
        'p-3 rounded-xl shrink-0 ring-1 ring-inset ring-black/5 dark:ring-white/5 transition-transform duration-500 group-hover:scale-110 group-hover:rotate-3',
        className,
      )}
    >
      <Icon className={cn('h-5 w-5', iconClassName)} />
    </div>
  );
}

interface CardHeaderRowProps extends Omit<
  ComponentProps<typeof CardHeader>,
  'title'
> {
  /** Leading element, usually a `CardIconTile`. */
  icon: ReactNode;
  /** Truncates to one line; a string title is also its own tooltip. */
  title: ReactNode;
  titleClassName?: string;
  /** Small uppercase line under the title; a string truncates. */
  subtitle?: ReactNode;
  /** Trailing elements such as a badge or the card menu. */
  actions?: ReactNode;
}

/** Icon, title over subtitle, and actions in one row; only the title column shrinks. */
export function CardHeaderRow({
  icon,
  title,
  titleClassName,
  subtitle,
  actions,
  className,
  ...props
}: CardHeaderRowProps) {
  return (
    <CardHeader
      className={cn(
        'relative flex flex-row items-center gap-4 pb-2 space-y-0 z-10',
        className,
      )}
      {...props}
    >
      {icon}
      <div className="flex-1 min-w-0 space-y-1">
        <CardTitle
          className={cn(
            'text-base font-medium truncate tracking-tight text-foreground/90 group-hover:text-primary transition-colors duration-300',
            titleClassName,
          )}
          title={typeof title === 'string' ? title : undefined}
        >
          {title}
        </CardTitle>
        {subtitle != null && subtitle !== false && (
          <div className="flex min-w-0 items-center gap-2 text-[10px] uppercase tracking-wider font-semibold text-muted-foreground/60">
            {typeof subtitle === 'string' ? (
              <span className="truncate" title={subtitle}>
                {subtitle}
              </span>
            ) : (
              subtitle
            )}
          </div>
        )}
      </div>
      {actions}
    </CardHeader>
  );
}

/** The `...` trigger of a card's dropdown menu; use inside `DropdownMenuTrigger asChild`. */
export function CardMenuButton({
  className,
  ...props
}: ComponentProps<typeof Button>) {
  return (
    <Button
      variant="ghost"
      size="icon"
      className={cn(
        'h-8 w-8 -mr-2 text-muted-foreground/40 hover:text-foreground transition-colors',
        className,
      )}
      {...props}
    >
      <MoreHorizontal className="h-4 w-4" />
      <span className="sr-only">
        <Trans>Open menu</Trans>
      </span>
    </Button>
  );
}

/** The muted strip of small metadata at the bottom of a card. */
export function CardMetaFooter({
  className,
  ...props
}: ComponentProps<typeof CardFooter>) {
  return (
    <CardFooter
      className={cn(
        'relative pt-0 text-[10px] text-muted-foreground flex justify-between items-center z-10 border-t border-border/40 mt-auto px-6 py-3 bg-muted/10',
        className,
      )}
      {...props}
    />
  );
}
