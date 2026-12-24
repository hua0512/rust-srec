import { lazy, Suspense, useMemo } from 'react';
import { createLazyFileRoute } from '@tanstack/react-router';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import { Filter as FilterIcon } from 'lucide-react';

import { queryKeys } from '@/api/query-keys';
import { Skeleton } from '@/components/ui/skeleton';
import { useDownloadStore } from '@/store/downloads';
import { getPlatformFromUrl } from '@/lib/platform';
import {
  deleteFilter,
  getStreamer,
  listFilters,
  listSessions,
  updateStreamer,
} from '@/server/functions';
import { DetailLoadError } from '@/components/shared/detail-page';
import { StreamerEditor } from '@/components/streamers/streamer-editor';
import { StreamerHeader } from '@/components/streamers/edit/streamer-header';
import { ActiveDownloadCard } from '@/components/streamers/edit/active-download-card';
import { RecentSessionsList } from '@/components/streamers/edit/recent-sessions-list';
import { StatusCheckHistory } from '@/components/streamers/edit/status-check-history';
import { EditStreamerSkeleton } from '@/components/streamers/edit/edit-streamer-skeleton';
import type { StreamerPayload } from '@/hooks/use-streamer-form';
import { useGoBack } from '@/hooks/use-go-back';
import { invalidateCredentialQueries } from '@/api/credential-profiles';
import { invalidateLintReport } from '@/components/pipeline/review/use-lint-report';

const StreamerFiltersTab = lazy(() =>
  import('@/components/streamers/edit/streamer-filters-tab').then((m) => ({
    default: m.StreamerFiltersTab,
  })),
);

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/streamers/$id/edit',
)({
  component: EditStreamerPage,
});

function EditStreamerPage() {
  const { id } = Route.useParams();
  const { stage } = Route.useSearch();
  const { i18n } = useLingui();
  const goBack = useGoBack('/streamers');
  const queryClient = useQueryClient();

  const {
    data: streamer,
    isLoading,
    error,
  } = useQuery({
    queryKey: queryKeys.streamers.detail(id),
    queryFn: () => getStreamer({ data: id }),
  });
  const { data: sessions, isLoading: isLoadingSessions } = useQuery({
    queryKey: queryKeys.sessions.list({ streamer_id: id }),
    queryFn: () => listSessions({ data: { streamer_id: id } }),
    enabled: !!id,
  });
  const { data: filters, isLoading: isFiltersLoading } = useQuery({
    queryKey: queryKeys.streamers.filters(id),
    queryFn: () => listFilters({ data: id }),
  });

  // A boolean, so the page re-renders when recording starts or stops rather
  // than on every progress tick; ActiveDownloadCard reads the figures.
  const isRecording = useDownloadStore(
    (state) => state.getFirstDownloadByStreamer(id) !== undefined,
  );

  const updateMutation = useMutation({
    mutationFn: (data: StreamerPayload) =>
      updateStreamer({ data: { id, data } }),
    onSuccess: () => {
      toast.success(i18n._(msg`Streamer updated successfully`));
      void queryClient.invalidateQueries({ queryKey: queryKeys.streamers.all });
      // The form also saves the account selection, and a changed URL can
      // move the streamer to another platform.
      void invalidateCredentialQueries(queryClient);
      void invalidateLintReport(queryClient);
    },
    onError: (error) => {
      toast.error(error.message || i18n._(msg`Failed to update streamer`));
    },
  });

  const deleteFilterMutation = useMutation({
    mutationFn: (filterId: string) =>
      deleteFilter({ data: { streamerId: id, filterId } }),
    onSuccess: () => {
      toast.success(i18n._(msg`Filter deleted successfully`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.streamers.filters(id),
      });
    },
    onError: (error) => {
      toast.error(error.message || i18n._(msg`Failed to delete filter`));
    },
  });

  const platform = useMemo(
    () => (streamer ? getPlatformFromUrl(streamer.url) : ''),
    [streamer],
  );

  if (isLoading) {
    return <EditStreamerSkeleton />;
  }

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

  return (
    <StreamerEditor
      mode="edit"
      pipelineStage={stage}
      streamer={streamer}
      onSubmit={(payload) =>
        updateMutation.mutate(payload, {
          // Navigate in the per-call callback, which React Query skips once
          // this page has unmounted, so a save that finishes after the user
          // has left does not step back again from wherever they are now.
          // Back rather than to `/streamers`, so the list reopens on the same
          // page with its filters and sorting.
          onSuccess: () => goBack({ ignoreBlocker: true }),
        })
      }
      isSubmitting={updateMutation.isPending}
      header={
        <StreamerHeader
          streamer={streamer}
          isRecording={isRecording}
          isLive={streamer.state === 'LIVE'}
          platform={platform}
        />
      }
      sidebar={
        <>
          {isRecording && <ActiveDownloadCard streamerId={id} />}
          <StatusCheckHistory streamerId={id} />
          <RecentSessionsList
            sessions={sessions?.items ?? []}
            isLoading={isLoadingSessions}
          />
        </>
      }
      extraTabs={[
        {
          value: 'filters',
          label: <Trans>Recording Filters</Trans>,
          icon: <FilterIcon className="h-4 w-4" />,
          count: filters?.length,
          content: (
            <Suspense fallback={<Skeleton className="h-64 w-full" />}>
              <StreamerFiltersTab
                streamerId={id}
                filters={filters ?? []}
                isLoading={isFiltersLoading}
                onDeleteFilter={(filterId) =>
                  deleteFilterMutation.mutate(filterId)
                }
              />
            </Suspense>
          ),
        },
      ]}
    />
  );
}
