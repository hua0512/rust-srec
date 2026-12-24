import { listTemplates } from '../functions/config';

const fetchBackendMock = vi.hoisted(() => vi.fn());

vi.mock('@/server/createServerFn', async () => ({
  createServerFn: (await import('../createServerFn.desktop')).createServerFn,
}));
vi.mock('../api', () => ({
  fetchBackend: fetchBackendMock,
  LONG_BACKEND_TIMEOUT_MS: 120_000,
}));

const TEMPLATES = Array.from({ length: 205 }, (_, index) => ({
  id: `template-${index}`,
  name: `Template ${index}`,
  usage_count: 0,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:00:00Z',
}));

describe('listTemplates', () => {
  it('returns the templates of every page', async () => {
    // As the backend does: 20 by default, and at most 100.
    fetchBackendMock.mockImplementation(async (path: string) => {
      const query = new URL(path, 'http://backend').searchParams;
      const limit = Math.min(Number(query.get('limit') ?? 20), 100);
      const offset = Number(query.get('offset') ?? 0);
      return {
        items: TEMPLATES.slice(offset, offset + limit),
        total: TEMPLATES.length,
        limit,
        offset,
      };
    });

    const listed = await listTemplates();

    expect(listed.map((template) => template.id)).toEqual(
      TEMPLATES.map((template) => template.id),
    );
    expect(fetchBackendMock).toHaveBeenCalledTimes(3);
  });
});
