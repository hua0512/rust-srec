import { saveBlob, saveUrl } from '../save-file';

const shell = vi.hoisted(() => ({
  desktop: false,
  report: (_payload: unknown) => {},
}));

vi.mock('@/utils/desktop', () => ({ isDesktopBuild: () => shell.desktop }));
vi.mock('@/utils/tauri', () => ({ isTauriRuntime: () => shell.desktop }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (
    _event: string,
    handler: (event: { payload: unknown }) => void,
  ) => {
    shell.report = (payload) => handler({ payload });
    return () => {};
  },
}));

const FILE_URL = 'https://backend.example/api/media/1/content?token=t';
const BLOB_URL = 'blob:tauri://localhost/1';

describe('saving files', () => {
  let followed: string[];

  beforeEach(() => {
    vi.useFakeTimers();
    shell.desktop = false;
    followed = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      followed.push(this.href);
    });
    URL.createObjectURL = () => BLOB_URL;
    URL.revokeObjectURL = () => {};
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('follows a link only after its reply turned out to be a file', async () => {
    const fetchMock = vi.fn(
      async () => new Response(null, { status: 404, statusText: 'Not Found' }),
    );
    vi.stubGlobal('fetch', fetchMock);
    await expect(saveUrl(FILE_URL, 'a.mp4')).rejects.toThrow('404 Not Found');
    expect(followed).toEqual([]);

    fetchMock.mockResolvedValue(new Response(null, { status: 200 }));
    await expect(saveUrl(FILE_URL, 'a.mp4')).resolves.toBeNull();
    expect(followed).toEqual([FILE_URL]);
  });

  it('counts a desktop save only once the shell wrote that file', async () => {
    shell.desktop = true;
    const settled = vi.fn();
    const saving = saveBlob(new Blob(['key']), 'key.txt').finally(settled);
    await vi.waitFor(() => expect(followed).toEqual([BLOB_URL]));

    shell.report({ url: BLOB_URL, status: 'started' });
    shell.report({
      url: `${BLOB_URL}1`,
      status: 'saved',
      path: '/other.txt',
      size: 3,
    });
    // A save that began may take any time to finish.
    await vi.advanceTimersByTimeAsync(3_600_000);
    expect(settled).not.toHaveBeenCalled();

    shell.report({ url: BLOB_URL, status: 'saved', path: '/key.txt', size: 3 });
    await expect(saving).resolves.toBe('/key.txt');
  });

  it('fetches a file only once while the desktop app is still writing it', async () => {
    shell.desktop = true;
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null)),
    );
    const saves = [saveUrl(FILE_URL), saveUrl(FILE_URL)];
    await vi.waitFor(() => expect(followed).toEqual([FILE_URL]));
    await vi.advanceTimersByTimeAsync(0);
    shell.report({ url: FILE_URL, status: 'saved', path: '/a.mp4', size: 1 });
    await expect(Promise.all(saves)).resolves.toEqual(['/a.mp4', '/a.mp4']);
    expect(followed).toEqual([FILE_URL]);

    const again = saveUrl(FILE_URL);
    await vi.waitFor(() => expect(followed).toHaveLength(2));
    shell.report({ url: FILE_URL, status: 'saved', path: '/b.mp4', size: 1 });
    await expect(again).resolves.toBe('/b.mp4');
  });

  it('follows the address a proxy redirected the check to', async () => {
    const checkedAt = (url: string) =>
      vi.stubGlobal(
        'fetch',
        vi.fn(async () =>
          Object.defineProperties(new Response(null), {
            redirected: { value: true },
            url: { value: url },
          }),
        ),
      );
    const plain = FILE_URL.replace('https:', 'http:');
    checkedAt(FILE_URL);
    await saveUrl(plain);
    checkedAt('https://backend.example/api/logging/archive?check=1');
    await saveUrl(
      'http://backend.example/api/logging/archive?ticket=2',
      '',
      'http://backend.example/api/logging/archive?check=1',
    );
    expect(followed).toEqual([
      FILE_URL,
      'https://backend.example/api/logging/archive?ticket=2',
    ]);
  });

  it('rejects a desktop save that failed, was cut short or never began', async () => {
    shell.desktop = true;
    const failing = saveBlob(new Blob(['key']), 'key.txt');
    await vi.waitFor(() => expect(followed).toHaveLength(1));
    shell.report({ url: BLOB_URL, status: 'failed' });
    await expect(failing).rejects.toThrow();

    const headers = { 'Content-Length': '500' };
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null, { headers })),
    );
    const cut = saveUrl(FILE_URL);
    await vi.waitFor(() => expect(followed).toHaveLength(2));
    shell.report({ url: FILE_URL, status: 'saved', path: '/a.mp4', size: 499 });
    await expect(cut).rejects.toThrow();

    const ignored = saveBlob(new Blob(['key']), 'key.txt');
    const rejected = expect(ignored).rejects.toThrow();
    await vi.waitFor(() => expect(followed).toHaveLength(3));
    await vi.advanceTimersByTimeAsync(60_000);
    await rejected;
  });
});
