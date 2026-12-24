/** The largest page the backend's list endpoints return, whatever limit a request asks for. */
const MAX_PAGE_SIZE = 100;

/**
 * Every item of a paginated list, for a view that shows the whole list, such as a picker. A list
 * with paging controls requests the page it shows instead.
 */
export async function fetchAllPages<T>(
  fetchPage: (page: {
    limit: number;
    offset: number;
  }) => Promise<{ items: T[]; total: number }>,
): Promise<T[]> {
  const items: T[] = [];
  for (let offset = 0; ; offset += MAX_PAGE_SIZE) {
    const page = await fetchPage({ limit: MAX_PAGE_SIZE, offset });
    items.push(...page.items);
    if (offset + MAX_PAGE_SIZE >= page.total) return items;
  }
}
