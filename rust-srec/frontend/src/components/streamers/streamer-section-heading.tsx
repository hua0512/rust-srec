import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { ChevronRight } from 'lucide-react';

import type { StreamerGroup } from '@/api/schemas/streamer';
import { cn } from '@/lib/utils';

const SECTIONS: Record<
  StreamerGroup,
  { title: MessageDescriptor; dot: string }
> = {
  live: { title: msg`Live now`, dot: 'bg-red-500' },
  attention: { title: msg`Needs attention`, dot: 'bg-amber-500' },
  waiting: { title: msg`Waiting`, dot: 'bg-muted-foreground/50' },
  disabled: { title: msg`Disabled`, dot: 'bg-muted-foreground/50' },
};

/** The heading over one group of streamers. With `onToggle` it folds the group. */
export function StreamerSectionHeading({
  group,
  count,
  expanded,
  onToggle,
}: {
  group: StreamerGroup;
  /** Streamers in the whole group, not only on this page, when known. */
  count?: number;
  expanded?: boolean;
  onToggle?: () => void;
}) {
  const { i18n } = useLingui();
  const { title, dot } = SECTIONS[group];
  const content = (
    <>
      {i18n._(title)}{' '}
      <span className="font-medium text-muted-foreground tabular-nums">
        {count}
      </span>
    </>
  );

  return (
    <h2 className="text-[15px] leading-6 font-semibold">
      {onToggle ? (
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={expanded}
          className="-ml-1 flex items-center gap-2 rounded-md px-1 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
        >
          <ChevronRight
            aria-hidden="true"
            className={cn(
              'size-4 text-muted-foreground transition-transform motion-reduce:transition-none',
              expanded && 'rotate-90',
            )}
          />
          {content}
        </button>
      ) : (
        <span className="flex items-center gap-2">
          <span
            aria-hidden="true"
            className={cn('size-2 shrink-0 rounded-full', dot)}
          />
          {content}
        </span>
      )}
    </h2>
  );
}
