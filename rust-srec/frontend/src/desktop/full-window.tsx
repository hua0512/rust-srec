import type { ComponentProps, ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

/** Rises into place once, for people who do not mind motion. */
export const ENTRANCE =
  'motion-safe:animate-in motion-safe:fade-in-0 motion-safe:slide-in-from-bottom-3 motion-safe:duration-500 motion-safe:fill-mode-both';

export function Brand({ className }: { className?: string }) {
  return (
    <div className={cn('flex items-center gap-2.5 font-semibold', className)}>
      <img src="/stream-rec-color.svg" alt="" className="size-7" />
      Rust-Srec
    </div>
  );
}

/**
 * A page that fills the window: what it says and offers on the left, a picture
 * on the right. In a narrow window the picture goes first.
 */
export function ArtPage({
  art,
  aside,
  children,
}: {
  art: string;
  /** Shown on the picture. Left out together with it, so nothing in it may be
   * needed to go on. */
  aside: ReactNode;
  children: ReactNode;
}) {
  return (
    <main className="grid min-h-dvh bg-background text-foreground min-[60rem]:grid-cols-[minmax(0,39rem)_minmax(0,1fr)]">
      <div className="flex min-w-0 flex-col px-8 py-10 sm:px-14 min-[60rem]:pl-18">
        <Brand className="shrink-0" />
        <div className="my-auto w-full max-w-[34rem] py-10">{children}</div>
      </div>
      <div className="hidden p-4 pl-0 min-[60rem]:block">
        <div
          className="sticky top-4 grid h-[calc(100dvh-2rem)] place-items-center overflow-hidden rounded-3xl bg-cover bg-[60%_100%] p-7 ring-1 ring-black/10 ring-inset dark:ring-white/10"
          style={{ backgroundImage: `url(${art})` }}
        >
          {aside}
        </div>
      </div>
    </main>
  );
}

export function PageTitle({ className, ...props }: ComponentProps<'h1'>) {
  return (
    <h1
      className={cn(
        'text-[2.75rem] leading-[1.06] font-bold tracking-[-0.04em] text-balance',
        className,
      )}
      {...props}
    />
  );
}

export function PageLead({ className, ...props }: ComponentProps<'p'>) {
  return (
    <p
      className={cn(
        'mt-3.5 text-[1.03rem] leading-normal text-pretty text-muted-foreground',
        className,
      )}
      {...props}
    />
  );
}

/** A dark card on a picture. Without blur, which would cost time to draw. */
export function ArtCard({ className, ...props }: ComponentProps<'div'>) {
  return (
    <div
      className={cn(
        'dark rounded-3xl border border-white/13 bg-[rgb(16_13_22/86%)] text-white shadow-[0_18px_50px_rgb(0_0_0/42%)]',
        className,
      )}
      {...props}
    />
  );
}

export function LargeButton({
  className,
  variant,
  ...props
}: ComponentProps<typeof Button>) {
  return (
    <Button
      variant={variant}
      className={cn(
        'h-11 rounded-xl px-5 text-[0.9rem] font-semibold has-[>svg]:px-4.5',
        (variant === undefined || variant === 'default') &&
          'shadow-lg shadow-primary/25',
        className,
      )}
      {...props}
    />
  );
}

/** A quiet action beside the main ones. */
export function TextButton({
  icon: Icon,
  className,
  children,
  ...props
}: ComponentProps<'button'> & { icon?: LucideIcon }) {
  return (
    <button
      type="button"
      className={cn(
        'inline-flex items-center gap-1.5 rounded-sm text-sm font-medium text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50',
        className,
      )}
      {...props}
    >
      {Icon && <Icon className="size-4" aria-hidden="true" />}
      {children}
    </button>
  );
}
