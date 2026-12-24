import type { ComponentType } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';
import { sessionQueryOptions } from '@/api/session';
import type { Session } from '@/api/schemas/session';
import { BackendApiError } from '@/lib/api-error';
import { newQueryClient, renderWithProviders } from '@/test/render';
import { testSession } from '@/test/session';
import { Route } from '../index.lazy';

const mocks = vi.hoisted(() => ({
  search: {} as { status?: string },
  listSessions: vi.fn(),
  deleteSessions: vi.fn(),
}));

vi.mock('@tanstack/react-router', async () => ({
  createLazyFileRoute: () => (opts: object) => ({
    ...opts,
    useSearch: () => mocks.search,
  }),
  Link: (await import('@/test/router')).MockLink,
  useLocation: ({
    select,
  }: {
    select: (location: { pathname: string }) => unknown;
  }) => select({ pathname: '/sessions' }),
  useNavigate: () => vi.fn(),
  useRouter: () => ({ invalidate: vi.fn() }),
}));
vi.mock('@/server/functions/sessions', () => ({
  listSessions: mocks.listSessions,
  deleteSessions: mocks.deleteSessions,
  deleteSession: vi.fn(),
}));

const SessionsPage = (Route as unknown as { component: ComponentType })
  .component;

function session(id: string, title: string): Session {
  return {
    id,
    streamer_id: 'streamer',
    streamer_name: 'Mochi',
    titles: [],
    events: [],
    title,
    start_time: '2026-08-25T12:00:00Z',
    end_time: '2026-08-25T13:00:00Z',
    output_count: 1,
    total_size_bytes: 1,
  };
}

const page = (...items: Session[]) => ({
  items,
  total: items.length,
  limit: 24,
  offset: 0,
});

async function openPage() {
  const client = newQueryClient();
  client.setQueryData(sessionQueryOptions.queryKey, testSession());
  const view = renderWithProviders(<SessionsPage />, { client });
  await screen.findByText('Night stream');
  fireEvent.click(screen.getByRole('button', { name: 'Select recordings' }));
  return view;
}

const selectPageButton = () =>
  screen.getByRole('button', { name: 'Select current page' });

beforeEach(() => {
  mocks.search = {};
  mocks.listSessions.mockReset();
  mocks.deleteSessions.mockReset();
});

describe('selecting sessions', () => {
  it('leaves out the rows of the last filter while the next one loads', async () => {
    mocks.listSessions.mockResolvedValueOnce(
      page(session('done-1', 'Night stream')),
    );
    const { rerender } = await openPage();
    let answer!: (value: ReturnType<typeof page>) => void;
    mocks.listSessions.mockReturnValueOnce(
      new Promise((resolve) => (answer = resolve)),
    );

    mocks.search = { status: 'active' };
    rerender(<SessionsPage />);

    expect(screen.getByText('Night stream')).toBeInTheDocument();
    expect(selectPageButton()).toBeDisabled();
    expect(
      screen.getByText('Night stream').closest('[inert]'),
    ).toBeInTheDocument();

    answer(page(session('live-1', 'Morning stream')));

    await screen.findByText('Morning stream');
    expect(selectPageButton()).toBeEnabled();
    expect(
      screen.getByText('Morning stream').closest('[inert]'),
    ).not.toBeInTheDocument();
  });

  it('says why a batch was refused and which session is in the way', async () => {
    const error = vi.spyOn(toast, 'error');
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.listSessions.mockResolvedValue(
      page(session('done-1', 'Night stream'), session('live-1', 'On air')),
    );
    const reason =
      "Cannot delete active session 'live-1' while it is still live";
    mocks.deleteSessions.mockRejectedValue(
      new BackendApiError(409, 'Conflict', { message: reason }),
    );
    await openPage();

    fireEvent.click(selectPageButton());
    fireEvent.click(screen.getByRole('button', { name: 'Delete selected' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));

    await waitFor(() =>
      expect(error).toHaveBeenCalledWith(reason, {
        description: 'Mochi - On air',
      }),
    );
  });
});
