import { useEffect, type ComponentType } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import { renderWithProviders } from '@/test/render';
import { Route } from '../index.lazy';

const SOURCE = 'https://source.example/room';

const mocks = vi.hoisted(() => ({
  search: { url: undefined as string | undefined },
  parseUrl: vi.fn(),
  parseUrlBatch: vi.fn(),
  createDirectDownload: vi.fn(),
  resolveUrl: vi.fn(),
  playerMounted: vi.fn(),
}));

vi.mock('@tanstack/react-router', () => ({
  createLazyFileRoute: () => (opts: object) => ({
    ...opts,
    useSearch: () => mocks.search,
  }),
  useNavigate: () => vi.fn(),
}));
vi.mock('@/server/functions', () => ({
  parseUrl: mocks.parseUrl,
  parseUrlBatch: mocks.parseUrlBatch,
  createDirectDownload: mocks.createDirectDownload,
}));
vi.mock('@/server/functions/parse', () => ({
  renewPlayback: vi.fn(),
  resolveUrl: mocks.resolveUrl,
}));
vi.mock('@/server/functions/direct-downloads', () => ({
  getDirectDownloadStats: vi.fn(),
  listDirectDownloads: vi.fn(),
}));
vi.mock('@/components/player/player-card', () => ({
  PlayerCard: function PlayerCard({ onDownload }: { onDownload?: () => void }) {
    useEffect(() => mocks.playerMounted(), []);
    return (
      <>
        <button onClick={onDownload}>Download stream</button>
        <Popover>
          <PopoverTrigger>Settings</PopoverTrigger>
          <PopoverContent>Latency</PopoverContent>
        </Popover>
      </>
    );
  },
}));

const parsed = {
  success: true,
  is_live: true,
  media_info: {
    streams: [
      {
        url: 'https://cdn.example/unsigned.flv',
        stream_format: 'flv',
        media_format: 'flv',
      },
    ],
  },
};

const Page = (Route as unknown as { component: ComponentType }).component;

const escape = (target: Element | Document = document) =>
  fireEvent.keyDown(target, { key: 'Escape' });

describe('player page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.search.url = undefined;
  });

  it('keeps players mounted in immersive mode and leaves it only on an Escape of its own', async () => {
    mocks.search.url = SOURCE;
    mocks.parseUrl.mockResolvedValue(parsed);
    renderWithProviders(<Page />);
    await screen.findByText('Settings');

    fireEvent.click(screen.getByRole('button', { name: 'Immersive Mode' }));
    const exits = () => screen.queryAllByText('Exit Immersive').length;
    expect(exits()).toBeGreaterThan(0);
    expect(mocks.playerMounted).toHaveBeenCalledOnce();

    fireEvent.click(screen.getByText('Settings'));
    escape(await screen.findByText('Latency'));
    await waitFor(() =>
      expect(screen.queryByText('Latency')).not.toBeInTheDocument(),
    );
    expect(exits()).toBeGreaterThan(0);

    escape();
    expect(exits()).toBe(0);
    expect(mocks.playerMounted).toHaveBeenCalledOnce();
  });

  it('downloads the completed address of a stream rather than the listed one', async () => {
    mocks.search.url = SOURCE;
    mocks.parseUrl.mockResolvedValue(parsed);
    mocks.resolveUrl.mockResolvedValue({
      success: true,
      stream_info: { url: 'https://cdn.example/signed.flv' },
    });
    renderWithProviders(<Page />);
    fireEvent.click(await screen.findByText('Download stream'));

    await waitFor(() =>
      expect(mocks.createDirectDownload).toHaveBeenCalledOnce(),
    );
    expect(mocks.createDirectDownload.mock.calls[0][0].data.url).toBe(
      'https://cdn.example/signed.flv',
    );
  });

  it('keeps the URLs of a batch that could not be added, with their reasons', async () => {
    mocks.parseUrlBatch.mockResolvedValue([
      parsed,
      { success: false, is_live: false, error: 'Room not found' },
    ]);
    renderWithProviders(<Page />);
    fireEvent.click(screen.getByRole('button', { name: 'Add Stream' }));
    fireEvent.click(screen.getByRole('button', { name: 'Batch URLs' }));
    const box = await screen.findByPlaceholderText(/stream2\.m3u8/);
    fireEvent.change(box, {
      target: { value: `${SOURCE}\nhttps://source.example/gone` },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Parse Batch' }));

    expect(await screen.findByText(/Room not found/)).toBeInTheDocument();
    expect(box).toHaveValue('https://source.example/gone');
    expect(mocks.playerMounted).toHaveBeenCalledOnce();
  });
});
