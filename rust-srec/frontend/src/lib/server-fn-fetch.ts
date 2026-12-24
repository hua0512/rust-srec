import type { CustomFetch } from '@tanstack/react-start';
import { BackendApiError } from '@/lib/api-error';

/**
 * `fetch` for the calls a browser makes to the server functions. A reverse
 * proxy on the way may answer such a call with an error page of its own, for
 * example when the body is too large or the answer takes too long. Start would
 * throw an error whose message is the source of that page.
 */
export const serverFnFetch: CustomFetch = async (input, init) => {
  const response = await fetch(input, init);
  const contentType = response.headers.get('content-type');
  if (!response.ok && contentType?.startsWith('text/html')) {
    throw new BackendApiError(
      response.status,
      response.statusText,
      await response.text(),
    );
  }
  return response;
};
