import { useState } from 'react';
import { withoutSessionToken } from '@/lib/url';

function sameTarget(
  a: string | null | undefined,
  b: string | null | undefined,
) {
  if (!a || !b) return a === b;
  return withoutSessionToken(a) === withoutSessionToken(b);
}

/**
 * Holds `url` still while only its session token changes, for a consumer that
 * starts over on a new URL, such as an open player. A URL for something else,
 * or a new `attempt`, takes effect with the token current at that moment.
 */
export function usePinnedSessionUrl<T extends string | null | undefined>(
  url: T,
  attempt = 0,
): T {
  const [pinned, setPinned] = useState({ url, attempt });
  if (pinned.attempt === attempt && sameTarget(pinned.url, url)) {
    return pinned.url;
  }
  setPinned({ url, attempt });
  return url;
}
