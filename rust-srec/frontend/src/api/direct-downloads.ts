import { queryOptions, type QueryClient } from '@tanstack/react-query';
import {
  getDirectDownloadStats,
  listDirectDownloads,
  type ListDirectDownloadsParams,
} from '@/server/functions/direct-downloads';

export const directDownloadQueryKeys = {
  all: ['direct-downloads'] as const,
  lists: () => [...directDownloadQueryKeys.all, 'list'] as const,
  list: (params: ListDirectDownloadsParams) =>
    [...directDownloadQueryKeys.lists(), params] as const,
  detail: (id: string) =>
    [...directDownloadQueryKeys.all, 'detail', id] as const,
  stats: () => [...directDownloadQueryKeys.all, 'stats'] as const,
};

export function directDownloadsListQueryOptions(
  params: ListDirectDownloadsParams,
) {
  return queryOptions({
    queryKey: directDownloadQueryKeys.list(params),
    queryFn: () => listDirectDownloads({ data: params }),
  });
}

export const directDownloadStatsQueryOptions = queryOptions({
  queryKey: directDownloadQueryKeys.stats(),
  queryFn: () => getDirectDownloadStats(),
});

export function invalidateDirectDownloadQueries(client: QueryClient) {
  return client.invalidateQueries({ queryKey: directDownloadQueryKeys.all });
}
