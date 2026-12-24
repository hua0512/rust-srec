import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { LayoutGrid } from 'lucide-react';

import { queryKeys } from '@/api/query-keys';
import { SessionList } from '@/components/sessions/session-list';
import { ListPagination } from '@/components/shared/list-pagination';
import { PageEmptyState } from '@/components/shared/list-panel';
import { QueryError } from '@/components/shared/query-error';
import { Skeleton } from '@/components/ui/skeleton';
import { useAccessToken } from '@/hooks/use-access-token';
import { useListPagination } from '@/hooks/use-list-pagination';
import { useUpdateSearch } from '@/hooks/use-update-search';
import { COMPACT_CARD_GRID } from '@/lib/grid';
import { cn } from '@/lib/utils';
import { listSessions } from '@/server/functions/sessions';

const RECORDINGS_POLL_MS = 30_000;

/** Every recording of one streamer, page by page. */
export function StreamerRecordings({
  streamerId,
  search,
}: {
  streamerId: string;
  /** The search params of the page, which hold the list's page and its size. */
  search: { page?: number; size?: number };
}) {
  const token = useAccessToken();
  const updateSearch = useUpdateSearch<typeof search>();
  const { page, pageSize, paginationProps } = useListPagination({
    search,
    updateSearch,
  });
  const filters = { streamer_id: streamerId, page, limit: pageSize };
  const query = useQuery({
    queryKey: queryKeys.sessions.list(filters),
    queryFn: () => listSessions({ data: filters }),
    placeholderData: keepPreviousData,
    refetchInterval: RECORDINGS_POLL_MS,
  });

  return (
    <div className="space-y-6 pb-20">
      {query.isError && !query.data ? (
        <QueryError
          title={<Trans>Failed to load recordings</Trans>}
          error={query.error}
          onRetry={() => void query.refetch()}
        />
      ) : query.isPending ? (
        <div className={cn(COMPACT_CARD_GRID, 'gap-4')}>
          {Array.from({ length: 8 }, (_, index) => (
            <Skeleton key={index} className="h-56 w-full rounded-xl" />
          ))}
        </div>
      ) : query.data?.items.length ? (
        <div
          className={cn(
            'transition-opacity duration-200',
            query.isPlaceholderData && 'opacity-60',
          )}
          aria-busy={query.isPlaceholderData}
          inert={query.isPlaceholderData}
        >
          <SessionList
            sessions={query.data.items}
            token={token}
            showStreamer={false}
          />
        </div>
      ) : (
        <PageEmptyState
          icon={LayoutGrid}
          title={<Trans>No recordings yet</Trans>}
          help={
            <Trans>Recordings appear here once this streamer goes live.</Trans>
          }
        />
      )}
      <ListPagination {...paginationProps} totalCount={query.data?.total} />
    </div>
  );
}
