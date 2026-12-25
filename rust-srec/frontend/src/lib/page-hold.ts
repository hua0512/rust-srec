import { useEffect } from 'react';

/**
 * What would be lost if the hidden page ended now. The desktop shell ends it to
 * free memory, and `desktop/page-release.ts` answers whether it may.
 */
let holds = 0;

export function isPageHeld(): boolean {
  return holds > 0;
}

/** Keeps the page until `work` has settled. */
export async function holdPageWhile<T>(work: Promise<T>): Promise<T> {
  holds += 1;
  try {
    return await work;
  } finally {
    holds -= 1;
  }
}

/** Keeps the page while `active`, for example for a draft it does not save. */
export function usePageHold(active: boolean): void {
  useEffect(() => {
    if (!active) return;
    holds += 1;
    return () => {
      holds -= 1;
    };
  }, [active]);
}
