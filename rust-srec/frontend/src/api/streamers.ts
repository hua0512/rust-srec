import { queryOptions } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import { getStreamer, listStreamers } from '@/server/functions/streamers';
import type { Priority } from '@/api/schemas/common';
import type { StreamerGroup } from '@/api/schemas/streamer';
import { getPreferredListPageSize } from '@/lib/pagination';

export type StreamersSortOption =
  | 'name-asc'
  | 'name-desc'
  | 'priority-desc'
  | 'priority-asc'
  | 'updated-desc';

/** The streamers page's URL search params that select which page is listed. */
export interface StreamersListSearch {
  page?: number;
  size?: number;
  q?: string;
  platform?: string;
  template?: string;
  group?: StreamerGroup;
  priority?: Priority;
  sort?: StreamersSortOption;
}

/**
 * One page of the streamers list for the given URL search params. The route
 * loader and the page read it through this factory so that the page finds the
 * entry the loader filled, on the server and on hover preloads alike.
 */
export function streamersListQueryOptions(search: StreamersListSearch) {
  const page = search.page ?? 1;
  const pageSize = search.size ?? getPreferredListPageSize();
  const searchText = search.q ?? '';
  const platformFilter = search.platform ?? 'all';
  const templateFilter = search.template ?? 'all';
  const groupFilter = search.group ?? 'all';
  const priorityFilter = search.priority ?? 'all';
  const sortOption = search.sort ?? 'default';

  return queryOptions({
    queryKey: queryKeys.streamers.list({
      page,
      pageSize,
      searchText,
      platformFilter,
      templateFilter,
      groupFilter,
      priorityFilter,
      sortOption,
    }),
    queryFn: () => {
      const platform = platformFilter === 'all' ? undefined : platformFilter;
      const template =
        templateFilter === 'all' || templateFilter === '__unassigned__'
          ? undefined
          : templateFilter;
      const group = groupFilter === 'all' ? undefined : groupFilter;
      const priority = priorityFilter === 'all' ? undefined : priorityFilter;
      const [sortBy, sortDir] =
        sortOption === 'default'
          ? [undefined, undefined]
          : (sortOption.split('-') as [
              'name' | 'priority' | 'updated',
              'asc' | 'desc',
            ]);
      return listStreamers({
        data: {
          page,
          limit: pageSize,
          search: searchText,
          platform,
          template,
          templateUnassigned: templateFilter === '__unassigned__',
          group,
          priority,
          sortBy: sortBy === 'updated' ? 'updated_at' : sortBy,
          sortDir,
        },
      });
    },
  });
}

/** One streamer, shared by its page, the page's loader and the breadcrumb. */
export function streamerQueryOptions(id: string) {
  return queryOptions({
    queryKey: queryKeys.streamers.detail(id),
    queryFn: () => getStreamer({ data: id }),
  });
}
