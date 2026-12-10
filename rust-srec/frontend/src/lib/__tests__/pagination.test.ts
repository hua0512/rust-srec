import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  clampPageIndex,
  DEFAULT_LIST_PAGE_SIZE,
  getPaginationPages,
  getPreferredListPageSize,
  LIST_PAGE_SIZE_STORAGE_KEY,
  setPreferredListPageSize,
  subscribePreferredListPageSize,
} from '../pagination';

it.each<[number, number, (number | 'ellipsis')[]]>([
  [0, 0, []],
  [1, 0, [0]],
  [7, 3, [0, 1, 2, 3, 4, 5, 6]],
  [10, 0, [0, 1, 'ellipsis', 9]],
  [10, 2, [0, 1, 2, 3, 'ellipsis', 9]],
  [10, 3, [0, 'ellipsis', 2, 3, 4, 'ellipsis', 9]],
  [10, 6, [0, 'ellipsis', 5, 6, 7, 'ellipsis', 9]],
  [10, 7, [0, 'ellipsis', 6, 7, 8, 9]],
  [10, 9, [0, 'ellipsis', 8, 9]],
])('lists %i pages around index %i', (totalPages, currentPage, expected) => {
  expect(getPaginationPages(totalPages, currentPage)).toEqual(expected);
});

// Deleting the last rows of the last page leaves the URL pointing past the end,
// and deleting every row leaves no pages at all.
it.each<[number, number, number]>([
  [0, 0, 0],
  [3, 3, 2],
])('clamps index %i into %i pages as %i', (pageIndex, totalPages, expected) => {
  expect(clampPageIndex(pageIndex, totalPages)).toBe(expected);
});

describe('preferred list page size store', () => {
  beforeEach(() => {
    localStorage.clear();
    setPreferredListPageSize(DEFAULT_LIST_PAGE_SIZE);
  });

  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it('persists non-default choices and clears storage when reset to default', () => {
    expect(getPreferredListPageSize()).toBe(24);

    setPreferredListPageSize(48);
    expect(localStorage.getItem(LIST_PAGE_SIZE_STORAGE_KEY)).toBe('48');
    expect(getPreferredListPageSize()).toBe(48);

    setPreferredListPageSize(24);
    expect(localStorage.getItem(LIST_PAGE_SIZE_STORAGE_KEY)).toBeNull();
    expect(getPreferredListPageSize()).toBe(24);
  });

  it('ignores corrupt or non-standard values in storage and writes', () => {
    localStorage.setItem(LIST_PAGE_SIZE_STORAGE_KEY, 'not-a-number');
    expect(getPreferredListPageSize()).toBe(24);

    localStorage.setItem(LIST_PAGE_SIZE_STORAGE_KEY, '25');
    expect(getPreferredListPageSize()).toBe(24);

    setPreferredListPageSize(48);
    setPreferredListPageSize(30);
    expect(getPreferredListPageSize()).toBe(48);
  });

  it('falls back to in-memory selection when localStorage writes throw', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('quota exceeded', 'QuotaExceededError');
    });

    setPreferredListPageSize(96);
    expect(getPreferredListPageSize()).toBe(96);

    vi.restoreAllMocks();
    setPreferredListPageSize(12);
    expect(localStorage.getItem(LIST_PAGE_SIZE_STORAGE_KEY)).toBe('12');
    expect(getPreferredListPageSize()).toBe(12);
  });

  it('notifies subscribers for matching storage events only', () => {
    const listener = vi.fn();
    const unsubscribe = subscribePreferredListPageSize(listener);

    window.dispatchEvent(
      new StorageEvent('storage', { key: 'unrelated-key', newValue: '1' }),
    );
    expect(listener).not.toHaveBeenCalled();

    window.dispatchEvent(
      new StorageEvent('storage', {
        key: LIST_PAGE_SIZE_STORAGE_KEY,
        newValue: '48',
      }),
    );
    expect(listener).toHaveBeenCalledTimes(1);

    // localStorage.clear() dispatches a storage event with key === null.
    window.dispatchEvent(new StorageEvent('storage', { key: null }));
    expect(listener).toHaveBeenCalledTimes(2);

    unsubscribe();
    setPreferredListPageSize(96);
    expect(listener).toHaveBeenCalledTimes(2);
  });
});
