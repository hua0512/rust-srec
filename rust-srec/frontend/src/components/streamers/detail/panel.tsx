import type { ReactNode } from 'react';

import { cardSurfaceVariants } from '@/components/ui/card';
import { cn } from '@/lib/utils';

/** A titled card of the streamer page, with an optional link beside its title. */
export function Panel({
  title,
  action,
  children,
  className,
}: {
  title: ReactNode;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section
      className={cn(
        cardSurfaceVariants(),
        '@container space-y-4 p-5',
        className,
      )}
    >
      <PanelHeading action={action}>{title}</PanelHeading>
      {children}
    </section>
  );
}

export function PanelHeading({
  action,
  children,
}: {
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
      <h2 className="flex items-center gap-2 text-[15px] leading-6 font-semibold">
        {children}
      </h2>
      {action}
    </div>
  );
}

/** Classes of the small link at the end of a panel's heading. */
export const PANEL_LINK =
  'inline-flex items-center gap-1 rounded-sm text-[13px] font-medium text-primary outline-none hover:underline focus-visible:ring-[3px] focus-visible:ring-ring/50';
