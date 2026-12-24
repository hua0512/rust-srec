import type { ComponentProps, ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';

import { cn } from '@/lib/utils';

function textOf(node: ReactNode): string | undefined {
  return typeof node === 'string' || typeof node === 'number'
    ? String(node)
    : undefined;
}

interface CardFieldProps extends Omit<ComponentProps<'div'>, 'title'> {
  label: ReactNode;
  icon?: LucideIcon;
  value: ReactNode;
  mono?: boolean;
  /**
   * Tooltip for the whole tile. Without one, the label and the value each show their
   * own text as a tooltip when they are plain strings, since either may be truncated.
   */
  title?: string;
  valueClassName?: string;
}

/** A small "label over value" tile inside a card. Both lines truncate to the tile width. */
export function CardField({
  label,
  icon: Icon,
  value,
  mono = false,
  title,
  className,
  valueClassName,
  ...props
}: CardFieldProps) {
  const labelText = title ? undefined : textOf(label);
  const valueText = title ? undefined : textOf(value);

  return (
    <div
      title={title}
      className={cn(
        'flex min-w-0 flex-col gap-0.5 rounded-md border border-transparent bg-muted/30 px-2 py-1.5 transition-colors group-hover:border-primary/5',
        className,
      )}
      {...props}
    >
      <span className="flex min-w-0 items-center gap-1 text-[11px] uppercase tracking-wider text-muted-foreground">
        {Icon && <Icon className="w-3 h-3 shrink-0" />}
        <span className="truncate" title={labelText}>
          {label}
        </span>
      </span>
      <span
        className={cn(
          'truncate text-xs font-medium text-foreground/90',
          mono && 'font-mono',
          valueClassName,
        )}
        title={valueText}
      >
        {value}
      </span>
    </div>
  );
}
