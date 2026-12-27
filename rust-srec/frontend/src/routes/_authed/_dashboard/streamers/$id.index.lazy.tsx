import { lazy, Suspense } from 'react';
import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import { useQuery } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';

import type { Streamer } from '@/api/schemas/streamer';
import { streamerQueryOptions } from '@/api/streamers';
import { DetailLoadError } from '@/components/shared/detail-page';
import { useStreamerLiveState } from '@/components/streamers/card/use-live-state';
import { StreamerHeader } from '@/components/streamers/detail/streamer-header';
import { StreamerOverview } from '@/components/streamers/detail/streamer-overview';
import { StreamerPageSkeleton } from '@/components/streamers/detail/streamer-page-skeleton';
import { StreamerRecordings } from '@/components/streamers/detail/streamer-recordings';
import { Skeleton } from '@/components/ui/skeleton';
import { useStreamerMutations } from '@/hooks/use-streamer-mutations';

// The settings bring the forms and the post-processing editors, more code than the rest of the
// page.
const StreamerSettings = lazy(() =>
  import('@/components/streamers/detail/streamer-settings').then((m) => ({
    default: m.StreamerSettings,
  })),
);

/** Picks up what the live connection does not report, such as edits elsewhere. */
const STREAMER_POLL_MS = 10_000;

export const Route = createLazyFileRoute('/_authed/_dashboard/streamers/$id/')({
  component: StreamerRoute,
});

function StreamerRoute() {
  const { id } = Route.useParams();
  const {
    data: streamer,
    isPending,
    error,
  } = useQuery({
    ...streamerQueryOptions(id),
    refetchInterval: STREAMER_POLL_MS,
  });

  if (isPending) return <StreamerPageSkeleton />;
  if (!streamer) {
    return (
      <DetailLoadError
        title={<Trans>Error loading streamer</Trans>}
        error={error}
        notFound={<Trans>Streamer not found</Trans>}
        back={{
          to: '/streamers',
          label: <Trans>Back to streamers</Trans>,
        }}
      />
    );
  }
  // Keyed, so that the settings form starts over for another streamer.
  return <StreamerPage key={streamer.id} streamer={streamer} />;
}

function StreamerPage({ streamer }: { streamer: Streamer }) {
  const search = Route.useSearch();
  const { tab, stage } = search;
  const navigate = useNavigate();
  const live = useStreamerLiveState(streamer);
  const { handleDelete, handleToggle } = useStreamerMutations();

  return (
    <div className="space-y-6">
      <StreamerHeader
        streamer={streamer}
        live={live}
        tab={tab}
        onToggle={(enabled) => handleToggle(streamer.id, enabled)}
        onDelete={() =>
          handleDelete(
            streamer.id,
            // Edits to a deleted streamer are not worth asking about.
            () => void navigate({ to: '/streamers', ignoreBlocker: true }),
          )
        }
      />
      {tab === 'settings' ? (
        <Suspense fallback={<Skeleton className="h-96 rounded-xl" />}>
          <StreamerSettings streamer={streamer} stage={stage} />
        </Suspense>
      ) : tab === 'recordings' ? (
        <StreamerRecordings streamerId={streamer.id} search={search} />
      ) : (
        <StreamerOverview streamer={streamer} live={live} />
      )}
    </div>
  );
}
