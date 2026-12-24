import type { ComponentProps, ReactNode } from 'react';

import { cn } from '@/lib/utils';

/** The row of links between the pages, or parts, of what the title names. */
export function PageTabs({ className, ...props }: ComponentProps<'nav'>) {
  return (
    <nav
      className={cn('flex gap-1 overflow-x-auto no-scrollbar', className)}
      {...props}
    />
  );
}

/** Classes of a link in `PageTabs`; `aria-current="page"` marks the open one. */
export const PAGE_TAB =
  'group/tab relative shrink-0 rounded-t-md px-3.5 pt-2 pb-3 text-sm font-medium text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-inset focus-visible:ring-ring/50 aria-[current=page]:text-foreground';

/** What a `PAGE_TAB` link contains: its name, underlined while it is open. */
export function PageTabLabel({ children }: { children: ReactNode }) {
  return (
    <>
      <span className="relative">{children}</span>
      <span
        aria-hidden="true"
        className="absolute inset-x-2.5 bottom-0 hidden h-0.5 rounded-t-full bg-primary group-aria-[current=page]/tab:block"
      />
    </>
  );
}
