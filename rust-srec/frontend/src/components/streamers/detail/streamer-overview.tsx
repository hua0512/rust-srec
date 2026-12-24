import type { ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { useQuery } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { ChevronRight } from 'lucide-react';
import { useShallow } from 'zustand/react/shallow';

import { queryKeys } from '@/api/query-keys';
import type { Streamer } from '@/api/schemas/streamer';
import { templatesQueryOptions } from '@/api/templates';
import { SessionCard } from '@/components/sessions/session-card';
import { QueryError } from '@/components/shared/query-error';
import {
  StreamerFixButton,
  type StreamerProblem,
} from '@/components/streamers/card/streamer-problem';
import type { StreamerLiveState } from '@/components/streamers/card/use-live-state';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { useAccessToken } from '@/hooks/use-access-token';
import { formatDate } from '@/lib/datetime';
import { cn } from '@/lib/utils';
import { listSessions } from '@/server/functions/sessions';
import { useDownloadStore } from '@/store/downloads';
import { CurrentRecording } from './current-recording';
import { Panel, PANEL_LINK, PanelHeading } from './panel';
import { StatusCheckHistory } from './status-check-history';

const RECORDINGS_POLL_MS = 30_000;

/** Finished recordings the overview shows. */
const LATEST_COUNT = 3;

/** States a single failure leads to, without raising the error count. */
const FAILED_STATES: readonly Streamer['state'][] = [
  'ERROR',
  'FATAL_ERROR',
  'NOT_FOUND',
  'OUT_OF_SPACE',
];

/**
 * What the last check failed with, folded away because it is often technical,
 * or null when it succeeded.
 */
function errorDetailsOf(streamer: Streamer) {
  const hasFailed =
    streamer.consecutive_error_count > 0 ||
    FAILED_STATES.includes(streamer.state);
  if (!streamer.last_error || !hasFailed) return null;
  return (
    <details className="text-[13px] text-muted-foreground">
      <summary className="w-fit cursor-pointer rounded-sm outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50">
        <Trans>Error details</Trans>
      </summary>
      <p className="mt-2 max-h-40 overflow-y-auto rounded-md border border-border/50 bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap wrap-anywhere">
        {streamer.last_error}
      </p>
    </details>
  );
}

function ProblemPanel({
  streamer,
  title,
  problem,
}: {
  streamer: Streamer;
  title: ReactNode;
  problem: StreamerProblem;
}) {
  return (
    <Panel
      title={
        <>
          <span
            aria-hidden="true"
            className="size-2 shrink-0 rounded-full bg-amber-500"
          />
          {title}
        </>
      }
      className="border-amber-500/45 bg-amber-500/5"
    >
      <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
        <p className="min-w-0 flex-1 basis-64 text-sm text-pretty">
          {problem.reason}
        </p>
        {problem.fix && (
          <StreamerFixButton streamerId={streamer.id} fix={problem.fix} />
        )}
      </div>
      {errorDetailsOf(streamer)}
    </Panel>
  );
}

/**
 * What is worth knowing about a streamer with no recording and no problem, such
 * as why a live one is not recorded yet. Nothing for one that is just offline
 * or disabled, which the badge in the header already says.
 */
function IdlePanel({
  streamer,
  isQueued,
  knowsDownloads,
}: {
  streamer: Streamer;
  isQueued: boolean;
  knowsDownloads: boolean;
}) {
  const isLive =
    streamer.enabled && streamer.state === 'LIVE' && knowsDownloads;
  // Any filter puts a live streamer in this state, not only a schedule.
  const isFilteredOut =
    streamer.enabled && streamer.state === 'OUT_OF_SCHEDULE';
  const errorDetails = errorDetailsOf(streamer);
  if (!isLive && !isFilteredOut && !errorDetails) return null;

  return (
    <Panel
      title={
        <>
          <span
            aria-hidden="true"
            className={cn(
              'size-2 shrink-0 rounded-full',
              isLive ? 'bg-red-500' : 'bg-muted-foreground/50',
            )}
          />
          {isLive ? (
            <Trans>Live now</Trans>
          ) : isFilteredOut ? (
            <Trans>Live, but held back by your recording filters</Trans>
          ) : (
            <Trans>The last check failed</Trans>
          )}
        </>
      }
    >
      {(isLive || isFilteredOut) && (
        <p className="text-lg leading-snug font-semibold tracking-tight">
          {isFilteredOut ? (
            <Trans>Recording starts once the stream matches them</Trans>
          ) : isQueued ? (
            <Trans>Waiting for a free download slot</Trans>
          ) : (
            <Trans>Recording is about to start</Trans>
          )}
        </p>
      )}
      {errorDetails}
    </Panel>
  );
}

function LatestRecordings({ streamerId }: { streamerId: string }) {
  const token = useAccessToken();
  const query = useQuery({
    // One more than shown, for the recording in progress that is left out.
    queryKey: queryKeys.sessions.list({
      streamer_id: streamerId,
      limit: LATEST_COUNT + 1,
    }),
    queryFn: () =>
      listSessions({
        data: { streamer_id: streamerId, limit: LATEST_COUNT + 1 },
      }),
    refetchInterval: RECORDINGS_POLL_MS,
  });
  const runningIds = useDownloadStore(
    useShallow((state) =>
      state
        .getDownloadsByStreamer(streamerId)
        .map((download) => download.sessionId),
    ),
  );
  const sessions = query.data?.items
    .filter((session) => !runningIds.includes(session.id))
    .slice(0, LATEST_COUNT);

  return (
    <section className="@container space-y-3">
      <PanelHeading
        action={
          Boolean(sessions?.length) && (
            <Link
              to="/streamers/$id"
              params={{ id: streamerId }}
              search={{ tab: 'recordings' }}
              replace
              className={PANEL_LINK}
            >
              <Trans>View all</Trans>
              <ChevronRight className="size-3.5" aria-hidden="true" />
            </Link>
          )
        }
      >
        <Trans>Latest recordings</Trans>
      </PanelHeading>
      {query.isError && !query.data ? (
        <QueryError
          title={<Trans>Failed to load recordings</Trans>}
          error={query.error}
          onRetry={() => void query.refetch()}
        />
      ) : sessions?.length === 0 ? (
        <p
          className={cn(
            cardSurfaceVariants(),
            'px-5 py-8 text-center text-sm text-muted-foreground',
          )}
        >
          <Trans>No recordings yet</Trans>
        </p>
      ) : (
        // A narrow page shows two, side by side, rather than a column of
        // covers that pushes the rest of the page away.
        <div className="grid grid-cols-2 gap-3 @xl:grid-cols-3 @xl:gap-4 [&>:nth-child(3)]:hidden @xl:[&>:nth-child(3)]:block">
          {sessions
            ? sessions.map((session) => (
                <div key={session.id} className="min-w-0">
                  <SessionCard
                    session={session}
                    token={token}
                    showStreamer={false}
                  />
                </div>
              ))
            : Array.from({ length: LATEST_COUNT }, (_, index) => (
                <Skeleton key={index} className="h-48 w-full rounded-xl" />
              ))}
        </div>
      )}
    </section>
  );
}

function SetupRow({
  label,
  children,
}: {
  label: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex items-baseline justify-between gap-4">
      <dt className="shrink-0 text-muted-foreground">{label}</dt>
      <dd className="min-w-0 text-right font-medium wrap-anywhere">
        {children}
      </dd>
    </div>
  );
}

function SetupPanel({ streamer }: { streamer: Streamer }) {
  const { i18n } = useLingui();
  const { data: templates } = useQuery(templatesQueryOptions);
  const template = streamer.template_id
    ? templates?.find(({ id }) => id === streamer.template_id)?.name
    : undefined;

  return (
    <Panel
      title={<Trans context="streamer setup">Setup</Trans>}
      action={
        <Link
          to="/streamers/$id"
          params={{ id: streamer.id }}
          search={{ tab: 'settings' }}
          replace
          className={PANEL_LINK}
        >
          <Trans context="streamer setup">Change</Trans>
          <ChevronRight className="size-3.5" aria-hidden="true" />
        </Link>
      }
    >
      <dl className="space-y-2.5 text-sm">
        <SetupRow label={<Trans>Template</Trans>}>
          {streamer.template_id ? (
            (template ?? '-')
          ) : (
            <Trans context="template">None</Trans>
          )}
        </SetupRow>
        <SetupRow label={<Trans>Priority</Trans>}>
          {streamer.priority === 'HIGH' ? (
            <Trans>High</Trans>
          ) : streamer.priority === 'LOW' ? (
            <Trans>Low</Trans>
          ) : (
            <Trans>Normal</Trans>
          )}
        </SetupRow>
        <SetupRow label={<Trans>Added</Trans>}>
          {formatDate(i18n.locale, streamer.created_at, {
            dateStyle: 'medium',
          })}
        </SetupRow>
        {/* Long values without spaces get a line of their own. */}
        <div className="space-y-0.5">
          <dt className="text-muted-foreground">
            <Trans>URL</Trans>
          </dt>
          <dd className="font-mono text-xs leading-5 wrap-anywhere">
            {streamer.url}
          </dd>
        </div>
        <div className="space-y-0.5">
          <dt className="text-muted-foreground">
            <Trans>ID</Trans>
          </dt>
          <dd className="font-mono text-xs leading-5 wrap-anywhere">
            {streamer.id}
          </dd>
        </div>
      </dl>
    </Panel>
  );
}

/** What a streamer is doing now, what they recorded last, and their setup. */
export function StreamerOverview({
  streamer,
  live: { isRecording, isQueued, knowsDownloads, status, problem },
}: {
  streamer: Streamer;
  live: StreamerLiveState;
}) {
  return (
    <div className="@container">
      <div className="grid grid-cols-1 items-start gap-6 @4xl:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="min-w-0 space-y-6">
          <CurrentRecording streamerId={streamer.id} />
          {!isRecording &&
            (problem ? (
              <ProblemPanel
                streamer={streamer}
                title={status.label}
                problem={problem}
              />
            ) : (
              <IdlePanel
                streamer={streamer}
                isQueued={isQueued}
                knowsDownloads={knowsDownloads}
              />
            ))}
          <LatestRecordings streamerId={streamer.id} />
        </div>
        <aside className="min-w-0 space-y-6">
          <StatusCheckHistory streamerId={streamer.id} />
          <SetupPanel streamer={streamer} />
        </aside>
      </div>
    </div>
  );
}
