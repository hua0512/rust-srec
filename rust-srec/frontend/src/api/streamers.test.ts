import {
  DEFAULT_LIST_PAGE_SIZE,
  setPreferredListPageSize,
} from '@/lib/pagination';
import { streamersListQueryOptions } from './streamers';

const listStreamersMock = vi.hoisted(() => vi.fn());

vi.mock('@/server/functions/streamers', () => ({
  listStreamers: listStreamersMock,
}));

describe('streamersListQueryOptions', () => {
  beforeEach(() => {
    localStorage.clear();
    setPreferredListPageSize(DEFAULT_LIST_PAGE_SIZE);
    listStreamersMock.mockReset();
    listStreamersMock.mockResolvedValue({
      items: [],
      total: 0,
      limit: 24,
      offset: 0,
      group_counts: { live: 0, attention: 0, waiting: 0, disabled: 0 },
    });
  });

  afterEach(() => {
    localStorage.clear();
  });

  it('turns the search params into the backend filters', async () => {
    const { queryFn } = streamersListQueryOptions({
      page: 3,
      size: 48,
      q: 'abc',
      platform: 'huya',
      template: '__unassigned__',
      group: 'attention',
      priority: 'HIGH',
      sort: 'updated-desc',
    });

    await (queryFn as () => Promise<unknown>)();

    expect(listStreamersMock).toHaveBeenCalledWith({
      data: {
        page: 3,
        limit: 48,
        search: 'abc',
        platform: 'huya',
        template: undefined,
        templateUnassigned: true,
        group: 'attention',
        priority: 'HIGH',
        sortBy: 'updated_at',
        sortDir: 'desc',
      },
    });
  });

  it('uses the remembered preferred page size when the URL omits size', async () => {
    setPreferredListPageSize(96);
    const options = streamersListQueryOptions({});
    expect(options.queryKey).toEqual(
      streamersListQueryOptions({ size: 96 }).queryKey,
    );

    await (options.queryFn as () => Promise<unknown>)();

    expect(listStreamersMock).toHaveBeenCalledWith(
      expect.objectContaining({
        data: expect.objectContaining({ page: 1, limit: 96 }),
      }),
    );
  });
});
