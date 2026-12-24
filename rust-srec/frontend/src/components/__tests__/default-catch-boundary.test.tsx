import { fireEvent, render, screen } from '@testing-library/react';
import { isDesktopBuild } from '@/utils/desktop';
import { providersWrapper } from '@/test/render';
import { DefaultCatchBoundary } from '../default-catch-boundary';

const mocks = vi.hoisted(() => ({ invalidate: vi.fn(), reload: vi.fn() }));

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
  rootRouteId: '__root__',
  useMatch: () => false,
  useRouter: () => ({ invalidate: mocks.invalidate }),
}));
vi.mock('@/utils/reload-page', () => ({ reloadPage: mocks.reload }));
vi.mock('@/utils/desktop', () => ({ isDesktopBuild: vi.fn(() => false) }));

const MISSING_PAGE = new TypeError(
  'Failed to fetch dynamically imported module: https://host.example/assets/player-Old1.js',
);

function showError(error: Error) {
  return render(<DefaultCatchBoundary error={error} reset={() => {}} />, {
    wrapper: providersWrapper(),
  });
}

beforeEach(() => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  vi.useFakeTimers();
  mocks.invalidate.mockClear();
  mocks.reload.mockClear();
  sessionStorage.clear();
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response(null)),
  );
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Lets the page find out whether the server answers. */
const settle = () => vi.advanceTimersByTimeAsync(0);

describe('a page whose files are gone after an upgrade', () => {
  it('is reloaded once, and by the button from then on', async () => {
    const { unmount } = showError(MISSING_PAGE);
    await settle();
    expect(mocks.reload).toHaveBeenCalledTimes(1);
    unmount();

    // The reloaded page fails the same way.
    showError(MISSING_PAGE);
    await settle();
    expect(mocks.reload).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Reload page' }));
    expect(mocks.reload).toHaveBeenCalledTimes(2);
    expect(mocks.invalidate).not.toHaveBeenCalled();
  });

  it('is reloaded again for a later upgrade', async () => {
    const { unmount } = showError(MISSING_PAGE);
    await settle();
    unmount();
    vi.advanceTimersByTime(60 * 60_000);
    showError(MISSING_PAGE);
    await settle();
    expect(mocks.reload).toHaveBeenCalledTimes(2);
  });

  it('stays while the server does not answer, or once the user has left it', async () => {
    vi.mocked(fetch).mockRejectedValueOnce(new TypeError('Failed to fetch'));
    showError(MISSING_PAGE).unmount();
    vi.mocked(fetch).mockResolvedValueOnce(new Response(null, { status: 502 }));
    const { unmount } = showError(MISSING_PAGE);
    await settle();
    unmount();
    showError(MISSING_PAGE).unmount();
    await settle();
    expect(mocks.reload).not.toHaveBeenCalled();

    // None of that counts as a reload.
    showError(MISSING_PAGE);
    await settle();
    expect(mocks.reload).toHaveBeenCalledTimes(1);
  });

  it('recognises a failure only Vite reports, such as a stylesheet', async () => {
    const missingStyles = new Error('Unable to preload CSS for /assets/a.css');
    window.dispatchEvent(
      Object.assign(new Event('vite:preloadError'), { payload: missingStyles }),
    );
    // The report alone also comes from a hovered link, so it reloads nothing.
    await settle();
    expect(mocks.reload).not.toHaveBeenCalled();

    showError(missingStyles);
    await settle();
    expect(mocks.reload).toHaveBeenCalledTimes(1);
  });
});

it.each([
  ['any other error', new Error('Request failed'), false],
  ['the desktop app', MISSING_PAGE, true],
])('asks the router to try again for %s', async (_, error, desktop) => {
  vi.mocked(isDesktopBuild).mockReturnValue(desktop);
  showError(error);
  await settle();
  fireEvent.click(screen.getByRole('button', { name: 'Try Again' }));
  expect(mocks.reload).not.toHaveBeenCalled();
  expect(mocks.invalidate).toHaveBeenCalledOnce();
});
