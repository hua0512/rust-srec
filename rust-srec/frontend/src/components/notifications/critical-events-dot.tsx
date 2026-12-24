import * as React from 'react';

import { NotificationBadge } from '@/components/ui/notification-badge';
import { useHydrated } from '@/hooks/use-hydrated';
import { useNotificationDot } from '@/hooks/use-notification-dot';

/** Red dot over the way to the event log while a critical event is unread. */
export function CriticalEventsDot({ className }: { className?: string }) {
  const { hasCriticalDot, isPending } = useNotificationDot();
  // The server never fetches the events, but they can already be here when a
  // page hydrates after the layout around it.
  const hydrated = useHydrated();
  // No badge until the first fetch settles, so a dot that is already on at
  // page load (or when the mobile sheet mounts) just appears.
  const dot = hydrated && !isPending ? hasCriticalDot : undefined;

  // A mount-time slide-in would replay whenever the dot mounts (e.g. in the
  // mobile drawer). Instead, slide only when it turns on while mounted, and
  // keep the flag until the slide finishes so an unrelated re-render can't
  // cut it short. Derived during render: an effect would paint the dot in
  // place for a frame before it slides.
  const [prevDot, setPrevDot] = React.useState(dot);
  const [entering, setEntering] = React.useState(false);
  if (dot !== prevDot) {
    setPrevDot(dot);
    setEntering(prevDot === false && dot === true);
  }

  if (dot === undefined) return null;
  return (
    <NotificationBadge
      open={dot}
      entering={entering}
      onEntered={() => setEntering(false)}
      className={className}
    >
      <span className="rs-notification-ping absolute h-3 w-3 rounded-full bg-red-500/60 blur-[1px]" />
      <span className="relative h-2 w-2 rounded-full bg-red-500 ring-2 ring-background shadow-[0_0_10px_rgba(239,68,68,0.6)]" />
    </NotificationBadge>
  );
}
