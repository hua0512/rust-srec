import { lazy, Suspense } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { Filter as FilterIcon } from 'lucide-react';
import { toast } from 'sonner';

import { invalidateCredentialQueries } from '@/api/credential-profiles';
import { queryKeys } from '@/api/query-keys';
import type { Stage } from '@/api/schemas';
import type { Streamer } from '@/api/schemas/streamer';
import { invalidateLintReport } from '@/components/pipeline/review/use-lint-report';
import { StreamerEditor } from '@/components/streamers/streamer-editor';
import { Skeleton } from '@/components/ui/skeleton';
import type { StreamerPayload } from '@/hooks/use-streamer-form';
import { deleteFilter, listFilters, updateStreamer } from '@/server/functions';

const StreamerFiltersTab = lazy(() =>
  import('./streamer-filters-tab').then((m) => ({
    default: m.StreamerFiltersTab,
  })),
);

/** The settings of one streamer and their recording filters. */
export function StreamerSettings({
  streamer,
  stage,
}: {
  streamer: Streamer;
  /** Opens the post-processing settings at this stage. */
  stage?: Stage;
}) {
  const { id } = streamer;
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const { data: filters, isLoading: isFiltersLoading } = useQuery({
    queryKey: queryKeys.streamers.filters(id),
    queryFn: () => listFilters({ data: id }),
  });

  const updateMutation = useMutation({
    mutationFn: (data: StreamerPayload) =>
      updateStreamer({ data: { id, data } }),
    onSuccess: (saved) => {
      toast.success(i18n._(msg`Streamer updated successfully`));
      queryClient.setQueryData(queryKeys.streamers.detail(id), saved);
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

  return (
    <StreamerEditor
      mode="edit"
      pipelineStage={stage}
      streamer={streamer}
      onSubmit={(payload, onSaved) =>
        updateMutation.mutate(payload, { onSuccess: onSaved })
      }
      isSubmitting={updateMutation.isPending}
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
