/**
 * Page sizes offered by card-grid list pages. Multiples of 12 fill 1/2/3/4-column
 * rows without trailing orphans and stay within the backend's 100-item limit.
 */
export const LIST_PAGE_SIZES = [12, 24, 48, 96] as const;

export type ListPageSize = (typeof LIST_PAGE_SIZES)[number];

/** Default number of items per page for card-grid list pages. */
export const DEFAULT_LIST_PAGE_SIZE: ListPageSize = 24;

export const LIST_PAGE_SIZE_STORAGE_KEY = 'rust-srec.list.pageSize';

export function isListPageSize(value: number): value is ListPageSize {
  return (LIST_PAGE_SIZES as readonly number[]).includes(value);
}

function parseListPageSize(raw: string | null): ListPageSize | null {
  if (!raw) return null;
  const parsed = Number(raw);
  return isListPageSize(parsed) ? parsed : null;
}

const pageSizeListeners = new Set<() => void>();
let inMemoryPageSize: ListPageSize | null = null;

function notifyPageSizeListeners(): void {
  for (const listener of pageSizeListeners) listener();
}

function onPageSizeStorage(event: StorageEvent): void {
  if (event.key === null || event.key === LIST_PAGE_SIZE_STORAGE_KEY) {
    inMemoryPageSize = null;
    notifyPageSizeListeners();
  }
}

/**
 * Remembered card-grid page size from `localStorage`, or
 * {@link DEFAULT_LIST_PAGE_SIZE} on the server / when unset or invalid.
 */
export function getPreferredListPageSize(): ListPageSize {
  if (typeof window === 'undefined') return DEFAULT_LIST_PAGE_SIZE;
  if (inMemoryPageSize !== null) return inMemoryPageSize;
  try {
    return (
      parseListPageSize(
        window.localStorage.getItem(LIST_PAGE_SIZE_STORAGE_KEY),
      ) ?? DEFAULT_LIST_PAGE_SIZE
    );
  } catch {
    return DEFAULT_LIST_PAGE_SIZE;
  }
}

/**
 * Persists a page size from {@link LIST_PAGE_SIZES} and notifies subscribers.
 * Removing the key for the default size keeps storage clean and syncs across tabs.
 */
export function setPreferredListPageSize(size: number): void {
  if (!isListPageSize(size)) return;
  if (typeof window === 'undefined') return;
  try {
    if (size === DEFAULT_LIST_PAGE_SIZE) {
      window.localStorage.removeItem(LIST_PAGE_SIZE_STORAGE_KEY);
    } else {
      window.localStorage.setItem(LIST_PAGE_SIZE_STORAGE_KEY, String(size));
    }
    inMemoryPageSize = null;
  } catch {
    // Storage unavailable; keep the selection in memory for this tab.
    inMemoryPageSize = size;
  }
  notifyPageSizeListeners();
}

/** Subscribe to page-size preference changes in this tab and across tabs. */
export function subscribePreferredListPageSize(
  listener: () => void,
): () => void {
  if (typeof window !== 'undefined' && pageSizeListeners.size === 0) {
    window.addEventListener('storage', onPageSizeStorage);
  }
  pageSizeListeners.add(listener);
  return () => {
    pageSizeListeners.delete(listener);
    if (typeof window !== 'undefined' && pageSizeListeners.size === 0) {
      window.removeEventListener('storage', onPageSizeStorage);
    }
  };
}

/** Zero-based page indices, with gaps between the current page and the ends. */
export function getPaginationPages(
  totalPages: number,
  currentPage: number,
): (number | 'ellipsis')[] {
  const pages: (number | 'ellipsis')[] = [];
  if (totalPages <= 7) {
    for (let i = 0; i < totalPages; i++) pages.push(i);
  } else {
    pages.push(0);
    if (currentPage > 2) pages.push('ellipsis');
    for (
      let i = Math.max(1, currentPage - 1);
      i <= Math.min(totalPages - 2, currentPage + 1);
      i++
    ) {
      pages.push(i);
    }
    if (currentPage < totalPages - 3) pages.push('ellipsis');
    pages.push(totalPages - 1);
  }
  return pages;
}

/**
 * The zero-based page index to show when `pageIndex` may lie past the last
 * page, as it does once a delete or a refetch shrinks the result set. An empty
 * result set has no pages, and its only valid index is the first.
 */
export function clampPageIndex(pageIndex: number, totalPages: number): number {
  return Math.max(0, Math.min(pageIndex, totalPages - 1));
}
