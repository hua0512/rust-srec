import { useQuery } from '@tanstack/react-query';
import { sessionQueryOptions } from '@/api/session';

/**
 * The signed-in session's current access token, for media URLs and sockets,
 * which carry it themselves instead of going through a server function.
 *
 * It follows every renewal. The `user` in the route context is the session as
 * it was at the last navigation, so its token runs out on a page left open.
 */
export function useAccessToken(): string | undefined {
  const { data: session } = useQuery(sessionQueryOptions);
  return session?.token.access_token;
}
