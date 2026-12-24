import { useQuery } from '@tanstack/react-query';

import { queryKeys } from '@/api/query-keys';
import { listSessions } from '@/server/functions/sessions';

const ACTIVE_SESSIONS = { active_only: true, limit: 100 } as const;

const NO_TITLES: ReadonlyMap<string, string> = new Map();

type SessionPage = Awaited<ReturnType<typeof listSessions>>;

function titlesByStreamer({ items }: SessionPage): ReadonlyMap<string, string> {
  return new Map(
    items.flatMap((session) =>
      session.streamer_id && session.title
        ? [[session.streamer_id, session.title] as const]
        : [],
    ),
  );
}

/**
 * The title of the stream each streamer is recording, by streamer ID. Nothing
 * is requested while `enabled` is false, for pages that show no live streamer.
 */
export function useLiveTitles(enabled: boolean): ReadonlyMap<string, string> {
  const { data } = useQuery({
    queryKey: queryKeys.sessions.list(ACTIVE_SESSIONS),
    queryFn: () => listSessions({ data: ACTIVE_SESSIONS }),
    select: titlesByStreamer,
    refetchInterval: 30_000,
    enabled,
  });
  return data ?? NO_TITLES;
}
