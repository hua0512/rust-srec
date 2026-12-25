import type { ComponentProps, ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';

import { cn } from '@/lib/utils';

import { IconTile, type Tone } from './icon-tile';

export function DesktopCard({
  className,
  ...props
}: ComponentProps<'section'>) {
  return (
    <section
      className={cn(
        'min-w-0 rounded-2xl border border-border bg-card text-card-foreground shadow-sm',
        className,
      )}
      {...props}
    />
  );
}

/** Rows of a list card, with a line between them. */
export function DesktopList({ children }: { children: ReactNode }) {
  return (
    <DesktopCard className="divide-y divide-border px-4.5 py-1.5">
      {children}
    </DesktopCard>
  );
}

export function DesktopRow({
  icon,
  tone,
  title,
  titleFor,
  description,
  descriptionId,
  children,
}: {
  icon: LucideIcon;
  tone: Tone;
  title: ReactNode;
  /** The control the title names. */
  titleFor?: string;
  description: ReactNode;
  descriptionId?: string;
  /** The controls at the end of the row. */
  children?: ReactNode;
}) {
  const Title = titleFor ? 'label' : 'div';
  return (
    <div className="flex min-h-16 items-center gap-3 py-2.5">
      <IconTile icon={icon} tone={tone} />
      <div className="min-w-0 flex-1">
        <Title
          {...(titleFor ? { htmlFor: titleFor } : {})}
          className="block text-sm font-medium"
        >
          {title}
        </Title>
        <p
          id={descriptionId}
          className="mt-0.5 text-[0.8rem] leading-snug break-words text-muted-foreground"
        >
          {description}
        </p>
      </div>
      {children}
    </div>
  );
}

/** The heading of a card: what it is about, and its state at the end. */
export function DesktopCardHeading({
  icon,
  tone,
  title,
  children,
}: {
  icon: LucideIcon;
  tone: Tone;
  title: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="flex items-center gap-2.5">
      <IconTile icon={icon} tone={tone} />
      <h2 className="min-w-0 flex-1 truncate font-semibold">{title}</h2>
      {children}
    </div>
  );
}
