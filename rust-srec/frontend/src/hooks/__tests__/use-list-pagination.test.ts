import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  DEFAULT_LIST_PAGE_SIZE,
  getPreferredListPageSize,
  LIST_PAGE_SIZE_STORAGE_KEY,
  setPreferredListPageSize,
} from '@/lib/pagination';
import { useListPagination } from '../use-list-pagination';

describe('useListPagination', () => {
  beforeEach(() => {
    localStorage.clear();
    setPreferredListPageSize(DEFAULT_LIST_PAGE_SIZE);
  });

  afterEach(() => {
    localStorage.clear();
  });

  it('uses remembered page size by default and lets an explicit URL param override without overwriting it', () => {
    setPreferredListPageSize(48);
    const updateSearch = vi.fn();

    const { result, rerender } = renderHook(
      ({ search }: { search: { page?: number; size?: number } }) =>
        useListPagination({ search, updateSearch }),
      {
        initialProps: {
          search: { page: 2 } as { page?: number; size?: number },
        },
      },
    );

    expect(result.current.page).toBe(2);
    expect(result.current.pageIndex).toBe(1);
    expect(result.current.pageSize).toBe(48);
    expect(result.current.offset).toBe(48);

    // Opening a shared link with `?size=12` renders 12 per page without
    // replacing the user's saved preference of 48.
    rerender({ search: { page: 2, size: 12 } });
    expect(result.current.pageSize).toBe(12);
    expect(result.current.offset).toBe(12);
    expect(getPreferredListPageSize()).toBe(48);
  });

  it('persists page-size changes, resets page, omits default size from URL, and supports limit param', () => {
    const updateSearch = vi.fn();

    const { result } = renderHook(() =>
      useListPagination({
        search: { page: 3, limit: undefined as number | undefined },
        updateSearch,
        sizeParam: 'limit',
      }),
    );

    act(() => result.current.onPageSizeChange(96));
    expect(getPreferredListPageSize()).toBe(96);
    expect(updateSearch).toHaveBeenLastCalledWith({
      limit: 96,
      page: undefined,
    });

    act(() => result.current.onPageSizeChange(DEFAULT_LIST_PAGE_SIZE));
    expect(getPreferredListPageSize()).toBe(DEFAULT_LIST_PAGE_SIZE);
    expect(updateSearch).toHaveBeenLastCalledWith({
      limit: undefined,
      page: undefined,
    });

    act(() => result.current.onPageIndexChange(0));
    expect(updateSearch).toHaveBeenLastCalledWith({ page: undefined });

    act(() => result.current.onPageIndexChange(2));
    expect(updateSearch).toHaveBeenLastCalledWith({ page: 3 });
  });

  it('keeps paginationProps referentially stable across unrelated rerenders and updates on cross-tab changes', () => {
    const updateSearch = vi.fn();

    const { result, rerender } = renderHook(
      ({ search }: { search: { page?: number; size?: number; q?: string } }) =>
        useListPagination({ search, updateSearch }),
      { initialProps: { search: { page: 1, q: 'a' } } },
    );

    const firstProps = result.current.paginationProps;
    rerender({ search: { page: 1, q: 'ab' } });
    expect(result.current.paginationProps).toBe(firstProps);

    act(() => {
      localStorage.setItem(LIST_PAGE_SIZE_STORAGE_KEY, '12');
      window.dispatchEvent(
        new StorageEvent('storage', {
          key: LIST_PAGE_SIZE_STORAGE_KEY,
          newValue: '12',
        }),
      );
    });

    expect(result.current.pageSize).toBe(12);
    expect(result.current.paginationProps).not.toBe(firstProps);
  });
});
