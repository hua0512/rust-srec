import type { LucideIcon } from 'lucide-react';

import { cn } from '@/lib/utils';

const TONES = {
  primary: 'border-primary/25 bg-primary/10 text-primary',
  green:
    'border-emerald-500/25 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
  blue: 'border-sky-500/25 bg-sky-500/10 text-sky-600 dark:text-sky-400',
  amber:
    'border-amber-500/25 bg-amber-500/10 text-amber-600 dark:text-amber-400',
  red: 'border-red-500/25 bg-red-500/10 text-red-600 dark:text-red-400',
} as const;

export type Tone = keyof typeof TONES;

export function IconTile({
  icon: Icon,
  tone,
  className,
}: {
  icon: LucideIcon;
  tone: Tone;
  className?: string;
}) {
  return (
    <span
      className={cn(
        'grid size-9 shrink-0 place-items-center rounded-lg border',
        TONES[tone],
        className,
      )}
    >
      <Icon className="size-[1.1rem]" aria-hidden="true" />
    </span>
  );
}

/** A short state, with a dot or an icon in front. */
export function StatePill({
  tone,
  icon: Icon,
  children,
  className,
}: {
  tone: Tone;
  icon?: LucideIcon;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <span
      className={cn(
        'inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-xs font-medium whitespace-nowrap',
        TONES[tone],
        className,
      )}
    >
      {Icon ? (
        <Icon className="size-3" strokeWidth={2.6} aria-hidden="true" />
      ) : (
        <span className="size-1.5 rounded-full bg-current" aria-hidden="true" />
      )}
      {children}
    </span>
  );
}
