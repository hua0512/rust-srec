import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { renderWithProviders } from '@/test/render';
import { QuickDownloadBar } from '../quick-download-bar';

const server = vi.hoisted(() => ({
  createDirectDownload: vi.fn(),
  createDirectDownloadsBatch: vi.fn(),
  probeDirectDownload: vi.fn(),
}));
vi.mock('@/server/functions/direct-downloads', () => ({
  ...server,
  getDirectDownloadStats: vi.fn(),
  listDirectDownloads: vi.fn(),
}));
vi.mock('@/server/functions/pipeline', () => ({
  listPipelinePresets: vi.fn(async () => ({ presets: [] })),
}));
vi.mock('@/server/functions', () => ({ listEngines: vi.fn(async () => []) }));
vi.mock('@/components/config/shared/proxy-route-picker', () => ({
  GLOBAL_ROUTE_INHERIT: null,
  ProxyRoutePicker: () => null,
  isFfmpegEngine: () => false,
}));

const probed = (name: string) => ({
  final_url: 'https://a.example/live.flv',
  format: 'flv',
  suggested_name: name,
  variants: [],
});

const urlField = () => screen.getByRole('textbox', { name: 'Stream URL' });
const click = (name: string) =>
  fireEvent.click(screen.getByRole('button', { name }));

async function startedWith() {
  click('Start Download');
  await waitFor(() =>
    expect(server.createDirectDownload).toHaveBeenCalledOnce(),
  );
  return server.createDirectDownload.mock.calls[0][0].data;
}

describe('QuickDownloadBar', () => {
  beforeEach(() => {
    for (const mock of Object.values(server)) mock.mockReset();
    server.createDirectDownload.mockResolvedValue({});
  });

  it('drops a suggested name when another URL replaces the probed one', async () => {
    server.probeDirectDownload.mockResolvedValue(probed('Name of A'));
    renderWithProviders(
      <QuickDownloadBar batchOpen={false} onBatchOpenChange={vi.fn()} />,
    );
    fireEvent.change(urlField(), {
      target: { value: 'https://a.example/live.flv' },
    });
    click('Probe');
    click('Options');
    await waitFor(() =>
      expect(screen.getByLabelText('Name (Optional)')).toHaveValue('Name of A'),
    );

    fireEvent.change(urlField(), {
      target: { value: 'https://b.example/live.flv' },
    });
    expect(await startedWith()).toMatchObject({
      url: 'https://b.example/live.flv',
      name: undefined,
    });
  });

  it('ignores a probe that finishes after the URL changed', async () => {
    let finishProbe!: (value: unknown) => void;
    server.probeDirectDownload.mockReturnValue(
      new Promise((resolve) => {
        finishProbe = resolve;
      }),
    );
    renderWithProviders(
      <QuickDownloadBar batchOpen={false} onBatchOpenChange={vi.fn()} />,
    );
    fireEvent.change(urlField(), {
      target: { value: 'https://a.example/live.flv' },
    });
    click('Probe');
    await waitFor(() =>
      expect(server.probeDirectDownload).toHaveBeenCalledOnce(),
    );
    fireEvent.change(urlField(), {
      target: { value: 'https://b.example/live.flv' },
    });
    await act(async () => finishProbe(probed('Name of A')));

    expect(await startedWith()).toMatchObject({
      url: 'https://b.example/live.flv',
      name: undefined,
    });
  });

  it('keeps the URLs of a batch that failed, with their reasons', async () => {
    const good = 'https://a.example/live.flv';
    const bad = 'https://b.example/live.flv';
    server.createDirectDownloadsBatch.mockResolvedValue({
      requested: 2,
      succeeded: 1,
      failed: 1,
      results: [
        { url: good, success: true },
        { url: bad, success: false, error: 'Unsupported stream' },
      ],
    });
    const onBatchOpenChange = vi.fn();
    renderWithProviders(
      <QuickDownloadBar batchOpen onBatchOpenChange={onBatchOpenChange} />,
    );
    const box = screen.getByLabelText('Stream URLs (one per line, up to 50)');
    fireEvent.change(box, { target: { value: `${good}\n${bad}` } });
    click('Start Batch');

    expect(await screen.findByText(/Unsupported stream/)).toBeInTheDocument();
    expect(box).toHaveValue(bad);
    expect(onBatchOpenChange).not.toHaveBeenCalled();
  });
});
