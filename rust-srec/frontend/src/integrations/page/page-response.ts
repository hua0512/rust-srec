/** True for a rendered page, as opposed to a server function or media reply. */
export function isPageResponse(response: Response): boolean {
  return response.headers.get('content-type')?.startsWith('text/html') ?? false;
}

/**
 * Renews a preference cookie's expiry with a page load only. The page sends
 * other requests all the time, and one that started before the user picked
 * something else would put the old choice back when its reply arrives.
 */
export function renewCookie(response: Response, setCookie: string): void {
  if (isPageResponse(response)) {
    response.headers.append('Set-Cookie', setCookie);
  }
}
