import { BackendApiError } from '../api-error';
import { serverFnFetch } from '../server-fn-fetch';

const answer = (body: string, init: ResponseInit) =>
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(body, init)));

afterEach(() => vi.unstubAllGlobals());

const PAGE = '<html>\r\n<head><title>504 Gateway Time-out</title></head>';

it("reports a proxy's error page by its status, not its source", async () => {
  answer(PAGE, {
    status: 504,
    statusText: 'Gateway Time-out',
    headers: { 'content-type': 'text/html' },
  });
  await expect(serverFnFetch('/_serverFn/x')).rejects.toThrow(
    /^HTTP 504 Gateway Time-out$/,
  );
});

it('leaves every other reply to the server function client', async () => {
  answer('Request refused', {
    status: 403,
    headers: { 'content-type': 'text/plain' },
  });
  const response = await serverFnFetch('/_serverFn/x');
  expect(response.status).toBe(403);
  await expect(response.text()).resolves.toBe('Request refused');
});

it('hides the source of an error page the backend request got', () => {
  expect(new BackendApiError(502, '', PAGE).message).toBe('HTTP 502');
  expect(new BackendApiError(500, '', 'disk full').message).toBe('disk full');
});
