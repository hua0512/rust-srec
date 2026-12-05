import type { ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';

import {
  Card,
  CardContent,
  CardDescription,
  CardTitle,
} from '@/components/ui/card';
import { cn } from '@/lib/utils';

interface SettingsCardProps {
  title: ReactNode;
  description?: ReactNode;
  icon: LucideIcon;
  iconColor?: string;
  iconBgColor?: string;
  tone?: 'default' | 'hero';
  badge?: ReactNode;
  footer?: ReactNode;
  children?: ReactNode;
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
  badge,
  footer,
  children,
  className,
  contentClassName,
  action,
}: SettingsCardProps) {
  const hasBody = children !== undefined;

  return (
    <Card className={cn('@container overflow-hidden py-0 gap-0', className)}>
      <div
        className={cn(
          'px-5 py-4 sm:px-6 flex flex-col @lg:flex-row @lg:items-center justify-between gap-3.5',
          hasBody && 'border-b border-border/50',
          tone === 'hero' &&
            'bg-[radial-gradient(640px_circle_at_0%_0%,color-mix(in_oklab,var(--primary)_9%,transparent),transparent_62%)]',
        )}
      >
        <div className="flex items-start @sm:items-center gap-3.5 min-w-0">
          <div
            className={cn(
              'h-10 w-10 rounded-xl border flex items-center justify-center shrink-0',
              iconBgColor
                ? cn('border-border/60', iconBgColor)
                : 'border-primary/20 bg-primary/10',
            )}
          >
            <Icon className={cn('w-5 h-5', iconColor)} aria-hidden="true" />
          </div>
          <div className="min-w-0 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle className="text-base font-semibold tracking-tight leading-snug">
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
          className={cn('@container px-5 py-5 sm:px-6', contentClassName)}
        >
          {children}
        </CardContent>
      )}
      {footer && <div className="border-t border-border/50">{footer}</div>}
    </Card>
  );
}
