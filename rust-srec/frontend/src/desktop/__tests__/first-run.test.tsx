import { fireEvent, screen, waitFor } from '@testing-library/react';

import {
  createStreamer,
  extractMetadata,
  parseUrlMetadata,
} from '@/server/functions';
import { stubDesktopBridge } from '@/test/desktop-bridge';
import { newQueryClient, renderWithProviders } from '@/test/render';

import { FirstRun } from '../first-run';

vi.mock('@/utils/desktop', () => ({ isDesktopBuild: () => true }));
vi.mock('@/server/functions/auth', () => ({ checkAuthFn: async () => null }));
vi.mock('@/server/functions', () => ({
  createStreamer: vi.fn(),
  extractMetadata: vi.fn(),
  parseUrlMetadata: vi.fn(),
}));

function start(link: string) {
  const shell = stubDesktopBridge({ setupDone: false });
  const onDone = vi.fn();
  renderWithProviders(
    <FirstRun queryClient={newQueryClient()} onDone={onDone} />,
  );
  fireEvent.change(
    screen.getByRole('textbox', { name: 'Link to a streamer' }),
    {
      target: { value: link },
    },
  );
  fireEvent.click(screen.getByRole('button', { name: 'Start recording' }));
  return {
    onDone,
    finished: () =>
      shell.invoke.mock.calls.some(([command]) => command === 'finish_setup'),
  };
}

describe('FirstRun', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('adds a streamer from nothing but a link and is done', async () => {
    vi.mocked(extractMetadata).mockResolvedValue({
      platform: 'Twitch',
    } as Awaited<ReturnType<typeof extractMetadata>>);
    // The site does not tell the name.
    vi.mocked(parseUrlMetadata).mockRejectedValue(new Error('blocked'));
    vi.mocked(createStreamer).mockResolvedValue({ id: 'new' } as Awaited<
      ReturnType<typeof createStreamer>
    >);
    const { onDone, finished } = start(' twitch.tv/aurora ');

    await waitFor(() => expect(onDone).toHaveBeenCalledWith('new'));
    expect(createStreamer).toHaveBeenCalledWith({
      data: { name: 'aurora', url: 'https://twitch.tv/aurora', enabled: true },
    });
    expect(finished()).toBe(true);
  });

  it('stays and says why when it cannot record from the site', async () => {
    vi.mocked(createStreamer).mockClear();
    vi.mocked(extractMetadata).mockResolvedValue({
      platform: null,
    } as Awaited<ReturnType<typeof extractMetadata>>);
    const { onDone, finished } = start('https://example.com/aurora');

    await screen.findByText('Rust-Srec cannot record from this site.');
    expect(createStreamer).not.toHaveBeenCalled();
    expect(onDone).not.toHaveBeenCalled();
    expect(finished()).toBe(false);
  });
});
