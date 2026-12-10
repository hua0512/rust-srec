import { useCallback, useMemo, useSyncExternalStore } from 'react';
import {
  DEFAULT_LIST_PAGE_SIZE,
  getPreferredListPageSize,
  setPreferredListPageSize,
  subscribePreferredListPageSize,
} from '@/lib/pagination';

function getServerPageSize() {
  return DEFAULT_LIST_PAGE_SIZE;
}

/**
 * Remembered card-grid page size, SSR-safe: hydrates with the default size,
 * then adopts `localStorage` and stays in sync across tabs.
 */
export function usePreferredListPageSize(): number {
  return useSyncExternalStore(
    subscribePreferredListPageSize,
    getPreferredListPageSize,
    getServerPageSize,
  );
}

type HasOptionalNumber<T, K extends string> = [keyof T & K] extends [never]
  ? never
  : { [P in K]?: number };

export interface ListPaginationBinding {
  pageIndex: number;
  pageSize: number;
  onPageIndexChange: (pageIndex: number) => void;
  onPageSizeChange: (pageSize: number) => void;
}

export interface UseListPaginationResult {
  /** One-based page number matching URL `?page=` and page-based APIs. */
  page: number;
  /** Zero-based page index matching `ListPagination` and offset math. */
  pageIndex: number;
  /** Active page size: URL param when set, otherwise the persisted preference. */
  pageSize: number;
  /** Zero-based row offset (`pageIndex * pageSize`) for offset-based APIs. */
  offset: number;
  onPageIndexChange: (pageIndex: number) => void;
  onPageSizeChange: (pageSize: number) => void;
  /** Memoized props to spread directly into `<ListPagination {...paginationProps} />`. */
  paginationProps: ListPaginationBinding;
}

/**
 * Shared URL-backed pagination state for card-grid list pages.
 *
 * An explicit URL size parameter overrides the remembered `localStorage`
 * preference without overwriting it, so shared links and bookmarks keep their
 * page size until the user picks a new size in the UI.
 */
export function useListPagination<
  TSearch extends { page?: number } & HasOptionalNumber<TSearch, 'size'>,
>(options: {
  search: TSearch;
  updateSearch: (updates: Partial<TSearch>) => void;
  sizeParam?: 'size';
}): UseListPaginationResult;
export function useListPagination<
  TSearch extends { page?: number } & HasOptionalNumber<TSearch, 'limit'>,
>(options: {
  search: TSearch;
  updateSearch: (updates: Partial<TSearch>) => void;
  sizeParam: 'limit';
}): UseListPaginationResult;
export function useListPagination<
  TSearch extends { page?: number; size?: number; limit?: number },
>({
  search,
  updateSearch,
  sizeParam = 'size',
}: {
  search: TSearch;
  updateSearch: (updates: Partial<TSearch>) => void;
  sizeParam?: 'size' | 'limit';
}): UseListPaginationResult {
  const preferredPageSize = usePreferredListPageSize();
  const page = search.page ?? 1;
  const pageIndex = page - 1;
  const urlPageSize = search[sizeParam];
  const pageSize =
    typeof urlPageSize === 'number' ? urlPageSize : preferredPageSize;
  const offset = pageIndex * pageSize;

  const onPageIndexChange = useCallback(
    (nextIndex: number) => {
      updateSearch({
        page: nextIndex > 0 ? nextIndex + 1 : undefined,
      } as Partial<TSearch>);
    },
    [updateSearch],
  );

  const onPageSizeChange = useCallback(
    (nextSize: number) => {
      setPreferredListPageSize(nextSize);
      updateSearch({
        [sizeParam]: nextSize === DEFAULT_LIST_PAGE_SIZE ? undefined : nextSize,
        page: undefined,
      } as Partial<TSearch>);
    },
    [sizeParam, updateSearch],
  );

  const paginationProps = useMemo<ListPaginationBinding>(
    () => ({
      pageIndex,
      pageSize,
      onPageIndexChange,
      onPageSizeChange,
    }),
    [pageIndex, pageSize, onPageIndexChange, onPageSizeChange],
  );

  return {
    page,
    pageIndex,
    pageSize,
    offset,
    onPageIndexChange,
    onPageSizeChange,
    paginationProps,
  };
}
