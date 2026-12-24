import { fetchBackend } from '../api';
import { getStreamerSummary, listStreamers } from '../functions/streamers';

vi.mock('@/server/createServerFn', async () => ({
  createServerFn: (await import('../createServerFn.desktop')).createServerFn,
}));
vi.mock('../api', () => ({ fetchBackend: vi.fn() }));

const STATES = { a: 'LIVE', b: 'NOT_FOUND', c: 'FATAL_ERROR', d: 'NOT_LIVE' };

beforeEach(() => {
  // Knows the state filter, but neither groups nor their counts.
  vi.mocked(fetchBackend).mockImplementation(async (path) => {
    const params = new URL(path, 'http://backend').searchParams;
    const states = params.get('state')?.split(',');
    const items = Object.entries(STATES)
      .filter(([, state]) => !states || states.includes(state))
      .map(([id, state]) => ({
        id,
        name: id,
        url: `https://www.twitch.tv/${id}`,
        platform_config_id: 'platform-twitch',
        state,
        priority: 'NORMAL',
        enabled: true,
        consecutive_error_count: 0,
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      }));
    const limit = Number(params.get('limit'));
    return {
      items: items.slice(0, limit),
      total: items.length,
      limit,
      offset: 0,
    };
  });
});

it('groups and filters streamers by their state', async () => {
  const all = await listStreamers({ data: {} });
  expect(all.items.map(({ id, group }) => [id, group])).toEqual([
    ['a', 'live'],
    ['b', 'attention'],
    ['c', 'attention'],
    ['d', 'waiting'],
  ]);

  const { items, total } = await listStreamers({
    data: { group: 'attention' },
  });
  expect(items.map(({ id }) => id)).toEqual(['b', 'c']);
  expect(total).toBe(2);
});

it('counts the groups by their states', async () => {
  expect(await getStreamerSummary()).toEqual({
    total: 4,
    live: 1,
    attention: 2,
    waiting: 1,
    disabled: 0,
  });
});
