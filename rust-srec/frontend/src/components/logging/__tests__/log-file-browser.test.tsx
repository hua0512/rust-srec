import { setupI18n } from '@lingui/core';
import { I18nProvider } from '@lingui/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';

import { LogFileBrowser } from '../log-file-browser';

const mocks = vi.hoisted(() => ({
  listLogFiles: vi.fn(),
  getLogsDownloadUrl: vi.fn(),
  toast: { loading: vi.fn(), success: vi.fn(), error: vi.fn() },
}));

vi.mock('@/server/functions/logging', () => ({
  listLogFiles: mocks.listLogFiles,
  getLogsDownloadUrl: mocks.getLogsDownloadUrl,
}));

vi.mock('sonner', () => ({ toast: mocks.toast }));

vi.mock('@/utils/env', () => ({ BASE_URL: '/api/' }));

vi.mock('motion/react', () => ({
  motion: {
    div: ({ children }: PropsWithChildren) => <div>{children}</div>,
  },
}));

const i18n = setupI18n({ locale: 'en', messages: { en: {} } });

function renderBrowser() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <I18nProvider i18n={i18n}>
        <LogFileBrowser />
      </I18nProvider>
    </QueryClientProvider>,
  );
}

describe('LogFileBrowser downloads', () => {
  let clicked: string[];

  beforeEach(() => {
    vi.clearAllMocks();
    clicked = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      clicked.push(this.href);
    });
    mocks.listLogFiles.mockResolvedValue({
      items: [
        {
          date: '2026-09-01',
          filename: 'rust-srec.2026-09-01.log',
          size_bytes: 2048,
        },
      ],
      total: 1,
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  // An archive link works once, so the one that was checked is used up.
  it('downloads a single day through a link the check did not use', async () => {
    for (const token of ['checked', 'followed']) {
      mocks.getLogsDownloadUrl.mockResolvedValueOnce({
        token,
        expires_at: '2026-09-01T00:10:00Z',
      });
    }
    const fetchMock = vi.fn(
      async (_url: string, _init: RequestInit) => new Response(null),
    );
    vi.stubGlobal('fetch', fetchMock);
    renderBrowser();

    fireEvent.click(
      await screen.findByTitle('Download all logs of 2026-09-01 as a zip'),
    );

    await waitFor(() => expect(clicked).toHaveLength(1));
    const url = new URL(clicked[0]);
    expect(url.pathname).toBe('/api/logging/archive');
    expect(url.searchParams.get('token')).toBe('followed');
    expect(url.searchParams.get('from')).toBe('2026-09-01');
    expect(url.searchParams.get('to')).toBe('2026-09-01');

    const [checkUrl, init] = fetchMock.mock.calls[0];
    expect(init.method).toBe('HEAD');
    url.searchParams.set('token', 'checked');
    expect(checkUrl).toBe(url.toString());
  });

  it('offers one download per day and lists every file', async () => {
    // Newest day first, 60 files a day, over the 100 files of one page.
    const files = ['2026-09-02', '2026-09-01'].flatMap((date) =>
      Array.from({ length: 60 }, (_, part) => ({
        date,
        filename: `rust-srec.log.${date}.${part}`,
        size_bytes: 1024,
      })),
    );
    mocks.listLogFiles.mockImplementation(
      ({ data }: { data: { limit: number; offset: number } }) =>
        Promise.resolve({
          items: files.slice(data.offset, data.offset + data.limit),
          total: files.length,
        }),
    );
    renderBrowser();

    expect(
      await screen.findByText('rust-srec.log.2026-09-01.59'),
    ).toBeInTheDocument();
    expect(
      screen.getAllByTitle(/^Download all logs of/).map((b) => b.title),
    ).toEqual([
      'Download all logs of 2026-09-02 as a zip',
      'Download all logs of 2026-09-01 as a zip',
    ]);
  });

  it('keeps the calendar open until both ends of the range are picked', async () => {
    vi.useFakeTimers({ toFake: ['Date'], now: new Date(2026, 8, 20, 12) });
    try {
      renderBrowser();
      await screen.findByTitle(/^Download all logs of/);

      fireEvent.click(
        screen.getByRole('button', { name: 'Select date range' }),
      );
      fireEvent.click(
        await screen.findByRole('button', { name: /September 3rd, 2026/ }),
      );
      fireEvent.click(
        screen.getByRole('button', { name: /September 8th, 2026/ }),
      );

      await waitFor(() =>
        expect(screen.queryByRole('dialog')).not.toBeInTheDocument(),
      );
      await waitFor(() =>
        expect(mocks.listLogFiles).toHaveBeenLastCalledWith({
          data: expect.objectContaining({
            from: '2026-09-03',
            to: '2026-09-08',
          }),
        }),
      );
    } finally {
      vi.useRealTimers();
    }
  });
});
