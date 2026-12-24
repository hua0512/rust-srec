import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';

import { StreamerAvatar } from '@/components/shared/streamer-avatar';
import { useNow } from '@/hooks/use-now';
import { formatLocalizedDuration, getDateFormatter } from '@/lib/datetime';
import { formatBytes } from '@/lib/format';
import { cn } from '@/lib/utils';

import { desktopInitialState, invokeDesktop } from './bridge';
import type { ActiveRecording } from './bridge-types';
import { FilesCard } from './files-card';
import { ArtCard } from './full-window';
import { ProblemPage } from './problem-page';
import { reportLines, useProblemLabels } from './start-failed';

const MISSED =
  'bg-[repeating-linear-gradient(-45deg,rgb(248_113_113/75%)_0_3px,rgb(248_113_113/18%)_0_7px)]';

/** More would not fit beside the page's texts. */
const SHOWN_RECORDINGS = 6;

/** The backend kept ending by itself and is not started again. */
export function RecorderStoppedPage({
  since,
  details,
  recordings,
}: {
  since: number;
  details: string;
  recordings: ActiveRecording[];
}) {
  const { i18n } = useLingui();
  const labels = useProblemLabels(<Trans>Start it again</Trans>);
  const time = getDateFormatter(i18n.locale, {
    hour: '2-digit',
    minute: '2-digit',
  }).format(since);
  const remote = desktopInitialState()?.backendMode === 'remote';
  return (
    <ProblemPage
      state={!remote && <Trans>Not recording since {time}</Trans>}
      title={
        remote ? (
          <Trans>Part of the app stopped.</Trans>
        ) : (
          <Trans>The recorder stopped.</Trans>
        )
      }
      lead={
        remote ? (
          <Trans>
            Rust-Srec restarted it three times, but it stopped again each time.
            Your server goes on recording.
          </Trans>
        ) : recordings.length > 0 ? (
          <Trans>
            Rust-Srec restarted it three times, but it stopped again each time.
            What it recorded before {time} is on your disk.
          </Trans>
        ) : (
          <Trans>
            Rust-Srec restarted it three times, but it stopped again each time.
          </Trans>
        )
      }
      labels={labels}
      onAgain={() => invokeDesktop('restart_desktop')}
      details={details}
      report={reportLines('The recorder kept ending by itself')}
      aside={
        recordings.length > 0 ? (
          <MissedCard since={since} time={time} recordings={recordings} />
        ) : (
          !remote && <FilesCard full={false} />
        )
      }
    />
  );
}

/** What was recorded until the backend stopped, and how much is missing. */
function MissedCard({
  since,
  time,
  recordings,
}: {
  since: number;
  time: string;
  recordings: ActiveRecording[];
}) {
  const { i18n } = useLingui();
  // A sleeping computer or a changed clock can put the times out of order.
  const now = Math.max(useNow(), since);
  const start = Math.min(...recordings.map((entry) => entry.startedAt), since);
  const span = Math.max(1, now - start);
  const at = (moment: number) =>
    Math.min(100, Math.max(0, ((moment - start) / span) * 100));
  const stoppedAt = at(since);
  const missed = Math.floor((now - since) / 60_000) * 60;
  const missedTime = formatLocalizedDuration(missed, i18n.locale);
  const more = recordings.length - SHOWN_RECORDINGS;
  return (
    <ArtCard className="w-full max-w-[30rem] px-6.5 pt-5.5 pb-4">
      <div className="mb-3 flex items-center justify-between gap-3">
        <h2 className="font-semibold">
          <Trans>Interrupted recordings</Trans>
        </h2>
        {missed > 0 && (
          <span className="flex items-center gap-1.5 text-[0.82rem] text-muted-foreground tabular-nums">
            <span
              className={cn('size-2.5 rounded-[3px]', MISSED)}
              aria-hidden="true"
            />
            <Trans>{missedTime} missed</Trans>
          </span>
        )}
      </div>
      <ul>
        {recordings.slice(0, SHOWN_RECORDINGS).map((entry) => {
          const size = formatBytes(entry.sizeBytes);
          return (
            <li key={entry.id} className="flex items-center gap-3 py-2">
              <StreamerAvatar
                src={entry.avatarUrl}
                name={entry.name}
                className="size-9"
                fallbackClassName="text-xs"
              />
              <div className="min-w-0 flex-1">
                <div className="mb-1.5 flex gap-3 text-[0.82rem]">
                  <span className="min-w-0 flex-1 truncate font-semibold">
                    {entry.name}
                  </span>
                  {entry.sizeBytes > 0 && (
                    <span className="text-muted-foreground tabular-nums">
                      <Trans>{size} kept</Trans>
                    </span>
                  )}
                </div>
                <div
                  className="relative h-3 overflow-hidden rounded bg-white/8"
                  aria-hidden="true"
                >
                  <span
                    className="absolute inset-y-0 min-w-1 bg-orange-500"
                    style={{
                      left: `${at(entry.startedAt)}%`,
                      right: `${100 - stoppedAt}%`,
                    }}
                  />
                  <span
                    className={cn('absolute inset-y-0 right-0', MISSED)}
                    style={{ left: `${stoppedAt}%` }}
                  />
                </div>
              </div>
            </li>
          );
        })}
      </ul>
      {more > 0 && (
        <p className="py-1 pl-12 text-[0.82rem] text-muted-foreground">
          <Trans>and {more} more</Trans>
        </p>
      )}
      <div
        className="relative mt-1 ml-12 h-5 text-xs text-muted-foreground tabular-nums"
        aria-hidden="true"
      >
        {stoppedAt > 22 && (
          <span>
            {getDateFormatter(i18n.locale, {
              hour: '2-digit',
              minute: '2-digit',
            }).format(start)}
          </span>
        )}
        <span
          className="absolute -translate-x-1/2 font-semibold text-red-400"
          style={{ left: `${Math.min(80, Math.max(8, stoppedAt))}%` }}
        >
          {time}
        </span>
        <span className="absolute right-0">
          <Trans>now</Trans>
        </span>
      </div>
    </ArtCard>
  );
}
