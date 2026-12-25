import { useEffect, type ReactNode } from 'react';

import { invokeDesktop, isDesktopRuntime } from './bridge';

let reported = false;

/** Tells the shell that there is something to see, so it shows the window. */
export function reportFirstContent(): void {
  if (reported || !isDesktopRuntime()) return;
  reported = true;
  invokeDesktop('frontend_ready').catch((error: unknown) => {
    // The shell shows the window anyway after a moment.
    console.warn('[desktop] could not report the first content:', error);
  });
}

/** Reports its content as the first one, once it is on screen. */
export function FirstContent({ children }: { children: ReactNode }) {
  useEffect(reportFirstContent, []);
  return children;
}
