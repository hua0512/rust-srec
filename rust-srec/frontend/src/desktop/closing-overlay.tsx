import { useEffect, useRef, useState } from 'react';
import { Plural, Trans } from '@lingui/react/macro';
import { Check, Loader2 } from 'lucide-react';

import { StatePill } from '@/components/config/desktop/icon-tile';
import { StreamerAvatar } from '@/components/shared/streamer-avatar';
import { formatBytes, formatTimecode } from '@/lib/format';
import { cn } from '@/lib/utils';

import city from './art/city.svg';
import night from './art/night.svg';
import ocean from './art/ocean.svg';
import type { ClosingRecording } from './bridge-types';

const BACKDROPS = [night, city, ocean];

/**
 * Covers the page while the backend finishes its recordings. As a modal dialog
 * it also covers the page's own dialogs and keeps every control behind it from
 * being used.
 */
export function ClosingOverlay({
  restarting,
  recordings,
}: {
  restarting: boolean;
  recordings: ClosingRecording[];
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = dialogRef.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  // Recordings end when the backend begins to stop.
  const [closedAt] = useState(Date.now);

  const saved = recordings.filter((entry) => entry.saved).length;
  const total = recordings.length;
  const recorded = total > 0;
  return (
    <dialog
      ref={dialogRef}
      // Escape must not close it.
      {...{ closedby: 'none' }}
      onCancel={(event) => event.preventDefault()}
      role="alertdialog"
      aria-labelledby="desktop-closing-title"
      aria-describedby="desktop-closing-description"
      className={cn(
        'desktop-closing m-0 size-full max-h-none max-w-none overflow-y-auto overscroll-contain bg-background text-foreground focus:outline-none',
        'animate-in fade-in-0 fill-mode-both duration-200',
        // Without recordings it is mostly over before anything could be read.
        !recorded && 'delay-300',
      )}
    >
      <div className="flex min-h-full flex-col items-center justify-center bg-[radial-gradient(48rem_28rem_at_50%_112%,color-mix(in_oklab,var(--primary)_24%,transparent),transparent_75%)] px-8 py-12 text-center">
        <h1
          id="desktop-closing-title"
          className="text-[2.4rem] leading-tight font-bold tracking-[-0.035em] text-balance"
        >
          {recorded ? (
            <Trans>Saving your recordings</Trans>
          ) : restarting ? (
            <Trans>Restarting Rust-Srec</Trans>
          ) : (
            <Trans>Closing Rust-Srec</Trans>
          )}
        </h1>
        <p
          id="desktop-closing-description"
          className="mt-2.5 text-muted-foreground"
        >
          {!recorded ? (
            <Trans>This takes a moment.</Trans>
          ) : restarting ? (
            <Trans>
              Rust-Srec starts again by itself as soon as they are saved.
            </Trans>
          ) : (
            <Trans>Rust-Srec closes by itself as soon as they are saved.</Trans>
          )}
        </p>
        {recorded && (
          <>
            <p role="status" className="sr-only">
              <Plural
                value={total}
                one={`${saved} of # recording saved`}
                other={`${saved} of # recordings saved`}
              />
            </p>
            <ul className="mt-9 flex w-full max-w-5xl flex-wrap justify-center gap-5">
              {recordings.map((entry, index) => (
                <li
                  key={entry.id}
                  className="w-full max-w-[19rem] min-w-0 rounded-2xl border border-border bg-card p-2 pb-3.5 text-left shadow-sm"
                >
                  <div
                    className="relative grid h-40 place-items-center overflow-hidden rounded-xl bg-cover bg-[50%_100%]"
                    style={{
                      backgroundImage: `url(${BACKDROPS[index % BACKDROPS.length]})`,
                    }}
                  >
                    <StreamerAvatar
                      src={entry.avatarUrl}
                      name={entry.name}
                      className="size-19 shadow-xl ring-3 ring-white/85"
                      fallbackClassName="text-xl"
                    />
                    <span className="absolute right-2 bottom-2 rounded-md bg-black/70 px-2 py-0.5 text-xs font-semibold text-white tabular-nums">
                      {formatTimecode((closedAt - entry.startedAt) / 1000)}
                    </span>
                  </div>
                  <div className="flex items-center gap-3 px-1.5 pt-3">
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-semibold">{entry.name}</div>
                      <div className="text-[0.8rem] text-muted-foreground tabular-nums">
                        {entry.sizeBytes > 0 &&
                          formatBytes(entry.sizeBytes, { decimals: 1 })}
                      </div>
                    </div>
                    {entry.saved ? (
                      <StatePill tone="green" icon={Check}>
                        <Trans>Saved</Trans>
                      </StatePill>
                    ) : (
                      <span className="flex items-center gap-1.5 text-[0.8rem] text-muted-foreground">
                        <Loader2
                          className="size-3.5 motion-safe:animate-spin"
                          aria-hidden="true"
                        />
                        <Trans>Saving</Trans>
                      </span>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
    </dialog>
  );
}
