import { isDesktopBuild } from '@/utils/desktop';
import { BASE_URL, getBaseUrl } from '@/utils/env';
import { getDesktopAccessToken } from '@/utils/session';

/** `path` under `base`, whether or not `base` ends in a slash. */
export function joinUrlPath(base: string, path: string): string {
  const trimmed = base.endsWith('/') ? base.slice(0, -1) : base;
  return `${trimmed}${path.startsWith('/') ? path : `/${path}`}`;
}

export interface StreamProxyTarget {
  desktopBuild: boolean;
  desktopToken: string | null;
  baseUrl: string;
}

/**
 * The stream proxy URL that fetches what `query` describes. The web build
 * serves the proxy from its own origin. The desktop build has no frontend
 * server, so its requests go to the backend and carry the session token; it
 * gets `null` without one.
 */
export function streamProxyUrl(
  query: URLSearchParams,
  { desktopBuild, desktopToken, baseUrl }: StreamProxyTarget,
): string | null {
  if (!desktopBuild) return `/stream-proxy?${query}`;
  if (!desktopToken) return null;
  const withToken = new URLSearchParams(query);
  withToken.set('token', desktopToken);
  return `${joinUrlPath(baseUrl, '/stream-proxy')}?${withToken}`;
}

/**
 * Image hosts of these platforms refuse requests that do not name the
 * platform's site as the referer, so their images load through the proxy. An
 * image belongs to the first entry whose text appears anywhere in its URL.
 */
const IMAGE_REFERERS: readonly (readonly [text: string, referer: string])[] = [
  ['douyin', 'https://live.douyin.com/'],
  ['huya', 'https://www.huya.com/'],
  ['douyu', 'https://www.douyu.com/'],
  ['bilibili', 'https://live.bilibili.com/'],
  ['hdslb.com', 'https://live.bilibili.com/'],
  ['acfun', 'https://live.acfun.cn/'],
];

/**
 * An image URL the browser can load: proxied with the referer its platform
 * requires, or unchanged when it needs none or a desktop build has no session
 * to proxy with.
 */
export function getProxiedUrl(url: string | null | undefined) {
  if (!url) return undefined;
  const lower = url.toLowerCase();
  const referer = IMAGE_REFERERS.find(([text]) => lower.includes(text))?.[1];
  if (!referer) return url;

  const desktopBuild = isDesktopBuild();
  const query = new URLSearchParams({
    url,
    headers: JSON.stringify({ Referer: referer }),
  });
  return (
    streamProxyUrl(query, {
      desktopBuild,
      desktopToken: desktopBuild ? getDesktopAccessToken() : null,
      baseUrl: BASE_URL,
    }) ?? url
  );
}

/**
 * Constructs a full URL for a media resource, handling base URLs and authentication tokens.
 * Uses relative paths to avoid SSR/client hydration mismatches.
 *
 * @param path The relative path or full URL of the media resource.
 * @param token The authentication token to append as a query parameter.
 * @returns The fully constructed URL, or null if the path is invalid.
 */
export function getMediaUrl(
  path: string | null | undefined,
  token?: string,
): string | null {
  if (!path) {
    return null;
  }

  // If it's already a full URL, use it as is
  if (path.startsWith('http')) {
    return path;
  }

  // Use relative URL by default to avoid SSR/client mismatch.
  // Path from backend typically starts with /api/...
  let fullUrl = path.startsWith('/') ? path : `/${path}`;

  if (token) {
    const separator = fullUrl.includes('?') ? '&' : '?';
    fullUrl += `${separator}token=${token}`;
  }

  // Absolute API bases, including the runtime-injected desktop backend (and
  // subpath-prefixed remote URLs such as `https://host/sub/api`), resolve
  // `/api/...` media paths under the API base without dropping the subpath.
  const apiBaseUrl = getBaseUrl();
  if (apiBaseUrl.startsWith('http://') || apiBaseUrl.startsWith('https://')) {
    if (
      (apiBaseUrl.endsWith('/api') || apiBaseUrl.endsWith('/api/')) &&
      (fullUrl === '/api' || fullUrl.startsWith('/api/'))
    ) {
      const relativeToApi = fullUrl.slice('/api'.length) || '/';
      return joinUrlPath(apiBaseUrl, relativeToApi);
    }
    return new URL(fullUrl, apiBaseUrl).toString();
  }

  return fullUrl;
}

/**
 * `url` without the session token, when it points at this app's backend, so
 * that two URLs differing only in a renewed token compare equal. In any other
 * URL a `token` parameter belongs to the address and is kept.
 */
export function withoutSessionToken(url: string): string {
  const apiBaseUrl = getBaseUrl();
  const toBackend =
    /^\/(?!\/)/.test(url) ||
    (/^https?:/.test(apiBaseUrl) &&
      url.startsWith(`${new URL(apiBaseUrl).origin}/`));
  const queryStart = url.indexOf('?');
  if (!toBackend || queryStart === -1) return url;
  const params = url
    .slice(queryStart + 1)
    .split('&')
    .filter((param) => !param.startsWith('token='));
  return `${url.slice(0, queryStart)}?${params.join('&')}`;
}

/**
 * Build the URL that saves a media output to disk.
 *
 * Same-origin an anchor's `download` attribute is enough, so the plain media URL
 * is returned. Cross-origin the attribute is ignored, and the request instead
 * asks the media route for `Content-Disposition: attachment`: the browser then
 * streams the response to disk without navigating away and without the
 * application ever holding the file — a recording can run to several gigabytes.
 *
 * Returns `null` when no URL can be built.
 */
export function getMediaDownloadUrl(
  outputId: string,
  token?: string,
): string | null {
  const url = getMediaUrl(
    `/api/media/${encodeURIComponent(outputId)}/content`,
    token,
  );
  if (!url || isSameOriginUrl(url)) {
    return url;
  }
  const separator = url.includes('?') ? '&' : '?';
  return `${url}${separator}download=1`;
}

/** Build the inline playback URL for one output file of a direct download. */
export function getDirectDownloadFileUrl(
  downloadId: string,
  fileIndex: number,
  token?: string,
): string | null {
  return getMediaUrl(
    `/api/direct-downloads/${encodeURIComponent(downloadId)}/files/${fileIndex}`,
    token,
  );
}

/**
 * Build the save-to-disk URL for one output file of a direct download.
 * Uses `download=1` cross-origin so the backend sends
 * `Content-Disposition: attachment` instead of navigating the window.
 */
export function getDirectDownloadFileDownloadUrl(
  downloadId: string,
  fileIndex: number,
  token?: string,
): string | null {
  const url = getDirectDownloadFileUrl(downloadId, fileIndex, token);
  if (!url || isSameOriginUrl(url)) {
    return url;
  }
  const separator = url.includes('?') ? '&' : '?';
  return `${url}${separator}download=1`;
}

/**
 * Build the WebSocket URL with JWT token as query parameter.
 * @param accessToken - JWT access token
 * @param endpoint - WebSocket endpoint path, optionally with a query string
 *   (default: /downloads/ws)
 */
export function buildWebSocketUrl(
  accessToken: string,
  endpoint: string = '/downloads/ws',
): string {
  const apiBaseUrl = getBaseUrl();

  let wsUrl: string;

  if (apiBaseUrl.startsWith('http://') || apiBaseUrl.startsWith('https://')) {
    const url = new URL(apiBaseUrl);
    const wsProtocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    wsUrl = `${wsProtocol}//${url.host}${url.pathname}`;
  } else if (typeof window !== 'undefined') {
    const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    const pathPrefix = apiBaseUrl.startsWith('/')
      ? apiBaseUrl
      : `/${apiBaseUrl}`;
    wsUrl = `${protocol}//${window.location.host}${pathPrefix}`;
  } else {
    // Fallback for SSR if no full URL is provided
    const pathPrefix = apiBaseUrl.startsWith('/')
      ? apiBaseUrl
      : `/${apiBaseUrl}`;
    wsUrl = `ws://localhost:12555${pathPrefix}`;
  }

  const basePath = wsUrl.replace(/\/$/, '');
  const path = endpoint.startsWith('/') ? endpoint : `/${endpoint}`;
  const separator = path.includes('?') ? '&' : '?';
  return `${basePath}${path}${separator}token=${accessToken}`;
}

/**
 * True when `url` resolves to the page's own origin.
 *
 * An anchor's `download` attribute is honoured only for a same-origin URL. A
 * cross-origin media link is otherwise an ordinary top-level navigation that
 * replaces the application with the raw file — which is what the desktop build
 * and any deployment with an absolute API base would do, because `getMediaUrl`
 * returns the backend's own origin there.
 *
 * Returns `false` off the browser and for a URL that cannot be resolved.
 */
export function isSameOriginUrl(url: string): boolean {
  if (typeof window === 'undefined') return false;
  try {
    return new URL(url, window.location.href).origin === window.location.origin;
  } catch {
    return false;
  }
}

const AUTH_REDIRECT_EXCLUDED_PATHS = ['/login', '/logout'] as const;

/**
 * Narrow a post-login redirect target to a path on this application, excluding
 * auth routes (`/login`, `/logout`) so sign-in cannot loop or immediately sign
 * back out.
 *
 * The value reaches us through the `redirect` search param, so it is attacker
 * controllable: anything that could resolve to another origin has to be
 * rejected. A target must therefore start with a single `/` — that also rules
 * out a scheme, which can only appear before the first `/` — and must not open
 * with `//` or `/\`, both of which browsers read as protocol-relative. Tabs,
 * newlines and carriage returns are removed from a URL before it is parsed, so
 * a value containing one is rejected rather than sanitized — a tab in
 * `/<tab>/example.com` would otherwise leave `//example.com`.
 *
 * @returns the path to navigate to, or `null` when it cannot be trusted.
 */
export function safeRedirectPath(value: unknown): string | null {
  if (typeof value !== 'string' || value.length === 0) return null;
  if (!value.startsWith('/')) return null;
  if (value.startsWith('//') || value.startsWith('/\\')) return null;
  if (value.includes('\t') || value.includes('\n') || value.includes('\r')) {
    return null;
  }

  let normalizedPath: string;
  try {
    const parsed = new URL(value, 'https://srec.invalid');
    if (
      parsed.origin !== 'https://srec.invalid' ||
      parsed.pathname.startsWith('//')
    ) {
      return null;
    }

    const decoded = decodeURIComponent(parsed.pathname);
    if (decoded.startsWith('//') || decoded.includes('\\')) return null;

    // Re-resolve after percent-decoding so encoded slashes next to dot-segments
    // (e.g. `/a/..%2flogout` or `/a/..%2f/evil.example`) cannot smuggle a
    // leading `//` or excluded auth route past the first URL pass. Escape
    // literal `%` first so valid paths such as `/sessions/100%25` survive.
    const resolved = new URL(
      decoded.replace(/%/g, '%25'),
      'https://srec.invalid',
    );
    if (
      resolved.origin !== 'https://srec.invalid' ||
      resolved.pathname.startsWith('//')
    ) {
      return null;
    }

    normalizedPath =
      decodeURIComponent(resolved.pathname)
        .replace(/\/+/g, '/')
        .replace(/\/+$/, '')
        .toLowerCase() || '/';
  } catch {
    return null;
  }

  if (
    AUTH_REDIRECT_EXCLUDED_PATHS.some(
      (excluded) =>
        normalizedPath === excluded ||
        normalizedPath.startsWith(`${excluded}/`),
    )
  ) {
    return null;
  }

  return value;
}

function isPlausibleDomainHost(host: string): boolean {
  const trimmed = host.replace(/\.$/, '');
  if (!trimmed.includes('.') || !/[a-zA-Z]/.test(trimmed)) {
    return false;
  }
  return trimmed.split('.').every((label) => {
    if (!label || label.startsWith('-') || label.endsWith('-')) {
      return false;
    }
    return /^[a-zA-Z0-9-]+$/.test(label);
  });
}

/**
 * Prepend `https://` when user input looks like a scheme-less domain URL
 * (such as `live.bilibili.com/12345` or `//live.bilibili.com/12345`).
 *
 * Inputs that already carry a scheme, contain whitespace or credentials, or do
 * not start with a multi-label domain name are returned trimmed unchanged so
 * URL validation still rejects malformed addresses.
 */
export function normalizeStreamerUrl(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed || /\s/.test(trimmed)) {
    return trimmed;
  }
  const beforeDelim = trimmed.split(/[/?#]/, 1)[0] ?? '';
  if (
    beforeDelim.endsWith(':') &&
    trimmed.slice(beforeDelim.length).startsWith('//')
  ) {
    return trimmed;
  }
  const candidate = trimmed.startsWith('//') ? trimmed.slice(2) : trimmed;
  if (!candidate || candidate.startsWith('/')) {
    return trimmed;
  }
  const authority = candidate.split(/[/?#]/, 1)[0] ?? '';
  if (authority.includes('@')) {
    return trimmed;
  }
  const colonIdx = authority.indexOf(':');
  let host = authority;
  if (colonIdx !== -1) {
    const port = authority.slice(colonIdx + 1);
    if (!port || !/^\d+$/.test(port)) {
      return trimmed;
    }
    host = authority.slice(0, colonIdx);
  }
  return isPlausibleDomainHost(host) ? `https://${candidate}` : trimmed;
}

/**
 * Whether `raw` is a valid HTTP(S) streamer URL after scheme-less domain
 * normalization.
 */
export function isValidStreamerUrl(raw: string): boolean {
  const normalized = normalizeStreamerUrl(raw);
  if (!normalized || /\s/.test(normalized)) {
    return false;
  }
  const rest = normalized.startsWith('https://')
    ? normalized.slice('https://'.length)
    : normalized.startsWith('http://')
      ? normalized.slice('http://'.length)
      : null;
  if (!rest || rest.startsWith('/')) {
    return false;
  }
  try {
    const parsed = new URL(normalized);
    return (
      (parsed.protocol === 'http:' || parsed.protocol === 'https:') &&
      parsed.hostname.length > 0
    );
  } catch {
    return false;
  }
}
