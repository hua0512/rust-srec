import { queryOptions } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import { getSystemHealth } from '@/server/functions/system';
import { getPipelineStats } from '@/server/functions/pipeline';
import { listSessions } from '@/server/functions/sessions';
import {
  getStreamerSummary,
  listStreamers,
} from '@/server/functions/streamers';

// The dashboard's summaries, shared by its route loader and the page so the
// page finds the entries the loader filled.

export const systemHealthQueryOptions = queryOptions({
  queryKey: queryKeys.health,
  queryFn: () => getSystemHealth(),
});

export const streamerSummaryQueryOptions = queryOptions({
  queryKey: queryKeys.streamers.summary(),
  queryFn: () => getStreamerSummary(),
});

export const pipelineStatsQueryOptions = queryOptions({
  queryKey: queryKeys.pipeline.stats(),
  queryFn: () => getPipelineStats(),
});

export const liveStreamersQueryOptions = queryOptions({
  queryKey: queryKeys.streamers.list({ limit: 100, state: 'LIVE' }),
  queryFn: () => listStreamers({ data: { limit: 100, state: 'LIVE' } }),
});

// Finished sessions only: the newest 20 of all sessions can all be live ones,
// which the dashboard's recordings do not show.
export const recentSessionsQueryOptions = queryOptions({
  queryKey: queryKeys.sessions.list({ limit: 20, active_only: false }),
  queryFn: () => listSessions({ data: { limit: 20, active_only: false } }),
});
