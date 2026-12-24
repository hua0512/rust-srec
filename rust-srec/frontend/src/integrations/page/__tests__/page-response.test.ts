import { linguiMiddleware } from '@/integrations/lingui/lingui-middleware';
import { themeMiddleware } from '@/integrations/theme/theme-middleware';
import { pageCacheMiddleware } from '../page-cache-middleware';

type Handler = (context: {
  request: Request;
  next: () => Promise<{ response: Response }>;
}) => Promise<{ response: Response }>;

const MIDDLEWARES = [pageCacheMiddleware, linguiMiddleware, themeMiddleware];

/** The headers a reply leaves the web server with. */
async function headersOf(
  response: Response,
  { path = '/dashboard', cookie = '' } = {},
) {
  const request = new Request(`http://nas:15275${path}`);
  // `Request` drops a cookie header, which only the browser may set.
  vi.spyOn(request.headers, 'get').mockImplementation((name) =>
    name === 'cookie' ? cookie : null,
  );
  for (const middleware of MIDDLEWARES) {
    const handler = (middleware as unknown as { options: { server: Handler } })
      .options.server;
    await handler({ request, next: () => Promise.resolve({ response }) });
  }
  return response.headers;
}

const page = () =>
  new Response('<html>', { headers: { 'content-type': 'text/html' } });
const reply = () =>
  new Response('{}', { headers: { 'content-type': 'application/json' } });

const CHOICES = 'theme=dark; app-locale=zh-CN';

describe('replies of the web server', () => {
  it('renews the theme and language with a page load', async () => {
    const cookies = (
      await headersOf(page(), { cookie: CHOICES })
    ).getSetCookie();
    expect(cookies).toEqual([
      expect.stringMatching(/^app-locale=zh-CN; Max-Age=\d+/),
      expect.stringMatching(/^theme=dark; Max-Age=\d+/),
    ]);
  });

  // It may answer after the user picked another theme or language.
  it('leaves both alone in any other reply', async () => {
    const headers = await headersOf(reply(), { cookie: CHOICES });
    expect(headers.getSetCookie()).toEqual([]);
  });

  it('remembers a language from the address across a redirect', async () => {
    const headers = await headersOf(new Response(null, { status: 307 }), {
      path: '/?locale=zh-CN',
    });
    expect(headers.getSetCookie()).toEqual([
      expect.stringMatching(/^app-locale=zh-CN/),
    ]);
  });

  it('keeps pages, which hold the access token, out of caches', async () => {
    expect((await headersOf(page())).get('cache-control')).toBe(
      'private, no-store',
    );
    expect((await headersOf(reply())).get('cache-control')).toBeNull();
  });
});
