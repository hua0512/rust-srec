import { createMiddleware } from '@tanstack/react-start';
import { isPageResponse } from './page-response';

/**
 * Keeps rendered pages out of every cache: a signed-in page carries the access
 * token in its hydration data. Static files do not pass through here and keep
 * the caching set for them in `vite.config.ts`.
 */
export const pageCacheMiddleware = createMiddleware({ type: 'request' }).server(
  async ({ next }) => {
    const result = await next();
    if (isPageResponse(result.response)) {
      result.response.headers.set('Cache-Control', 'private, no-store');
    }
    return result;
  },
);
