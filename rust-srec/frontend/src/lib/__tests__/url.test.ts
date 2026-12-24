import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  getMediaDownloadUrl,
  getMediaUrl,
  isValidStreamerUrl,
  normalizeStreamerUrl,
  safeRedirectPath,
  withoutSessionToken,
} from '../url';

describe('safeRedirectPath', () => {
  it('keeps a path on this application, search string included', () => {
    expect(safeRedirectPath('/sessions')).toBe('/sessions');
    expect(safeRedirectPath('/sessions?page=2&status=active')).toBe(
      '/sessions?page=2&status=active',
    );
    expect(safeRedirectPath('/pipeline/jobs/abc#logs')).toBe(
      '/pipeline/jobs/abc#logs',
    );
  });

  it.each([
    ['an absolute URL', 'https://evil.example/steal'],
    ['a protocol-relative URL', '//evil.example/steal'],
    ['a backslash-escaped origin', '/\\evil.example/steal'],
    ['a javascript URL', 'javascript:alert(1)'],
    ['a relative path', 'dashboard'],
    ['an empty string', ''],
    ['a non-string', 42],
    ['nothing at all', undefined],
  ])('rejects %s', (_label, value) => {
    expect(safeRedirectPath(value)).toBeNull();
  });

  it('rejects a path carrying characters browsers strip from URLs', () => {
    // `/\t/evil.example` reads as `//evil.example` once the tab is removed.
    expect(safeRedirectPath('/\t/evil.example')).toBeNull();
    expect(safeRedirectPath('/\n/evil.example')).toBeNull();
    expect(safeRedirectPath('/\r/evil.example')).toBeNull();
  });

  it('rejects auth routes and dot-segment protocol-relative bypasses', () => {
    expect(safeRedirectPath('/login?redirect=/dashboard')).toBeNull();
    expect(safeRedirectPath('/Logout')).toBeNull();
    expect(safeRedirectPath('/%6cogout')).toBeNull();
    expect(safeRedirectPath('/logout/confirm')).toBeNull();
    expect(safeRedirectPath('/a/..//logout')).toBeNull();
    expect(safeRedirectPath('/a/..%2flogout')).toBeNull();
    expect(safeRedirectPath('/a/..//evil.example')).toBeNull();
    expect(safeRedirectPath('/a/../\\evil.example')).toBeNull();
    expect(safeRedirectPath('/login-help')).toBe('/login-help');
    expect(safeRedirectPath('/sessions/100%25')).toBe('/sessions/100%25');
  });
});

describe('getMediaDownloadUrl', () => {
  // The same-origin cases need a relative API base; a developer's `.env` or
  // shell may point the build at another origin.
  beforeEach(() => {
    vi.stubEnv('VITE_API_BASE_URL', '');
    vi.stubEnv('API_BASE_URL', '');
    vi.stubEnv('BACKEND_URL', '');
  });

  afterEach(() => {
    vi.unstubAllEnvs();
    delete (globalThis as { __RUST_SREC_BACKEND_URL__?: unknown })
      .__RUST_SREC_BACKEND_URL__;
  });

  it('leaves a same-origin URL to the anchor download attribute', () => {
    expect(getMediaDownloadUrl('abc', 'tok')).toBe(
      '/api/media/abc/content?token=tok',
    );
  });

  // An absolute API base — the desktop build and any split deployment — puts
  // the media route on another origin, where only the attachment header makes
  // the browser save the response instead of navigating to it.
  it('asks for an attachment when the media route is cross-origin', () => {
    (
      globalThis as { __RUST_SREC_BACKEND_URL__?: unknown }
    ).__RUST_SREC_BACKEND_URL__ = 'http://127.0.0.1:12555';

    expect(getMediaDownloadUrl('abc', 'tok')).toBe(
      'http://127.0.0.1:12555/api/media/abc/content?token=tok&download=1',
    );
  });

  it('escapes the output id', () => {
    expect(getMediaDownloadUrl('a/b')).toBe('/api/media/a%2Fb/content');
  });
});

describe('desktop media URLs', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
  });

  it('prefers the injected desktop origin over configured API bases', () => {
    vi.stubGlobal('__TAURI_INTERNALS__', {});
    vi.stubGlobal('__RUST_SREC_BACKEND_URL__', 'http://127.0.0.1:12555/');
    vi.stubEnv('API_BASE_URL', 'https://server.example/api');
    vi.stubEnv('BACKEND_URL', 'https://fallback.example');
    vi.stubEnv('VITE_API_BASE_URL', 'https://browser.example/api');

    expect(getMediaUrl('/api/media/abc/content', 'tok')).toBe(
      'http://127.0.0.1:12555/api/media/abc/content?token=tok',
    );
    expect(getMediaDownloadUrl('abc', 'tok')).toBe(
      'http://127.0.0.1:12555/api/media/abc/content?token=tok&download=1',
    );
  });

  it('keeps existing query parameters when adding a token', () => {
    vi.stubGlobal('__TAURI_INTERNALS__', {});
    vi.stubGlobal('__RUST_SREC_BACKEND_URL__', 'http://127.0.0.1:12555');

    expect(getMediaUrl('api/media/abc/content?download=1', 'tok')).toBe(
      'http://127.0.0.1:12555/api/media/abc/content?download=1&token=tok',
    );
  });

  it('preserves remote backend subpath prefixes when resolving /api media URLs', () => {
    vi.stubGlobal('__TAURI_INTERNALS__', {});
    vi.stubGlobal('__RUST_SREC_BACKEND_URL__', 'https://srec.example.com/sub');

    expect(getMediaUrl('/api/media/abc/content', 'tok')).toBe(
      'https://srec.example.com/sub/api/media/abc/content?token=tok',
    );
    expect(getMediaDownloadUrl('abc', 'tok')).toBe(
      'https://srec.example.com/sub/api/media/abc/content?token=tok&download=1',
    );
  });
});

describe('normalizeStreamerUrl and isValidStreamerUrl', () => {
  it.each([
    ['live.bilibili.com/4063253', 'https://live.bilibili.com/4063253', true],
    [
      '  live.bilibili.com/4063253  ',
      'https://live.bilibili.com/4063253',
      true,
    ],
    ['//live.bilibili.com/4063253', 'https://live.bilibili.com/4063253', true],
    ['twitch.tv/SomeOne', 'https://twitch.tv/SomeOne', true],
    ['example.com:8443/live', 'https://example.com:8443/live', true],
    [
      'example.com/watch?next=https://other.com',
      'https://example.com/watch?next=https://other.com',
      true,
    ],
    ['example.com../live', 'example.com../live', false],
    ['https://LIVE.BILIBILI.COM/5050', 'https://LIVE.BILIBILI.COM/5050', true],
    ['http://live.bilibili.com/6', 'http://live.bilibili.com/6', true],
    ['ftp://live.bilibili.com/6', 'ftp://live.bilibili.com/6', false],
    ['javascript:alert(1)', 'javascript:alert(1)', false],
    ['not-a-url', 'not-a-url', false],
    ['12345', '12345', false],
    ['127.0.0.1/live', '127.0.0.1/live', false],
    ['/live/123', '/live/123', false],
    ['http:///room', 'http:///room', false],
    ['live.bilibili.com/1 2', 'live.bilibili.com/1 2', false],
    ['user:pass@live.bilibili.com/6', 'user:pass@live.bilibili.com/6', false],
  ])('normalizes %s -> %s (valid=%s)', (input, expected, valid) => {
    expect(normalizeStreamerUrl(input)).toBe(expected);
    expect(isValidStreamerUrl(input)).toBe(valid);
  });
});

describe('withoutSessionToken', () => {
  afterEach(() => vi.unstubAllEnvs());

  it('drops only the token this app adds to its backend URLs', () => {
    vi.stubEnv('VITE_API_BASE_URL', 'http://recorder.lan/sub/api');
    expect(withoutSessionToken('/api/media/1/content?token=a&download=1')).toBe(
      '/api/media/1/content?download=1',
    );
    expect(
      withoutSessionToken('http://recorder.lan/sub/api/media/1?a=1&token=b'),
    ).toBe('http://recorder.lan/sub/api/media/1?a=1');
    for (const url of [
      'https://cdn.example/live.flv?token=a',
      '//cdn.example/live.flv?token=a',
    ]) {
      expect(withoutSessionToken(url)).toBe(url);
    }
  });
});
