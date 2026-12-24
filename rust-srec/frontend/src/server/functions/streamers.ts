import { createServerFn } from '@/server/createServerFn';
import { parseInput, validateWith } from '../validate';
import { fetchBackend, LONG_BACKEND_TIMEOUT_MS } from '../api';
import { backendPath, PathIdSchema, withQuery } from '../backend-path';
import {
  StreamerSchema,
  StreamerListSchema,
  StreamerGroupSchema,
  STREAMER_GROUP_STATES,
  type StreamerGroup,
  type StreamerGroupCounts,
  CreateStreamerSchema,
  UpdateStreamerSchema,
  ExtractMetadataResponseSchema,
  PrioritySchema,
  BatchStreamerRequestSchema,
  BatchResponseSchema,
} from '../../api/schemas';
import { z } from 'zod';
import { removeEmpty } from '@/lib/format';
import { StreamerCheckHistoryEntrySchema } from '@/api/schemas/check-history';
import { isValidStreamerUrl, normalizeStreamerUrl } from '@/lib/url';

export {
  StreamerCheckHistoryEntrySchema,
  type StreamerCheckHistoryEntry,
} from '@/api/schemas/check-history';

const StreamerFiltersSchema = z.object({
  page: z.number().optional(),
  limit: z.number().optional(),
  search: z.string().optional(),
  platform: z.string().optional(),
  template: z.string().optional(),
  templateUnassigned: z.boolean().optional(),
  group: StreamerGroupSchema.optional(),
  priority: PrioritySchema.removeDefault().optional(),
  sortBy: z.enum(['name', 'priority', 'updated_at']).optional(),
  sortDir: z.enum(['asc', 'desc']).optional(),
});

// `PrioritySchema` carries a schema-level default, and Zod applies a default
// through `.optional()`. Keeping it here would turn a partial update such as the
// enable toggle into a priority overwrite, because the backend treats a present
// `priority` as the new value.
const StreamerUpdateSchema = UpdateStreamerSchema.extend({
  priority: PrioritySchema.removeDefault().optional(),
});

export interface StreamerSummary extends StreamerGroupCounts {
  total: number;
}

const StreamerSummarySchema = StreamerListSchema.pick({
  total: true,
  group_counts: true,
});

/** The streamers of a group by their states, for a backend without groups. */
function setGroupStates(params: URLSearchParams, group: StreamerGroup) {
  params.delete('group');
  params.set('state', STREAMER_GROUP_STATES[group].join(','));
}

export const getStreamerSummary = createServerFn({ method: 'GET' }).handler(
  async (): Promise<StreamerSummary> => {
    // `limit=0` returns the counts without any streamer, and skips the per-row
    // credential and proxy lookups on the backend.
    const fetchCounts = async (params: URLSearchParams) =>
      StreamerSummarySchema.parse(
        await fetchBackend(withQuery('/streamers', params)),
      );
    const { total, group_counts } = await fetchCounts(
      new URLSearchParams({ limit: '0' }),
    );
    if (group_counts) return { total, ...group_counts };

    const countOf = async (group: StreamerGroup) => {
      const params = new URLSearchParams({ limit: '0' });
      setGroupStates(params, group);
      return (await fetchCounts(params)).total;
    };
    const [live, attention, waiting, disabled] = await Promise.all([
      countOf('live'),
      countOf('attention'),
      countOf('waiting'),
      countOf('disabled'),
    ]);
    return { total, live, attention, waiting, disabled };
  },
);

export const listStreamers = createServerFn({ method: 'GET' })
  .validator(validateWith(StreamerFiltersSchema.default({})))
  .handler(async ({ data }) => {
    // Backend endpoint expects query params with offset-based pagination
    const params = new URLSearchParams();
    // Convert page-based pagination to offset-based
    const limit = data.limit ?? 20;
    if (data.page && data.page > 1) {
      const offset = (data.page - 1) * limit;
      params.set('offset', offset.toString());
    }
    params.set('limit', limit.toString());
    if (data.search) params.set('search', data.search);
    if (data.platform) params.set('platform', data.platform);
    if (data.template) params.set('template', data.template);
    if (data.templateUnassigned) params.set('template_unassigned', 'true');
    if (data.group) params.set('group', data.group);
    if (data.priority) params.set('priority', data.priority);
    if (data.sortBy) params.set('sort_by', data.sortBy);
    if (data.sortDir) params.set('sort_dir', data.sortDir);

    const fetchList = async () =>
      StreamerListSchema.parse(
        await fetchBackend(withQuery('/streamers', params)),
      );
    const list = await fetchList();
    if (!data.group || list.group_counts) return list;
    setGroupStates(params, data.group);
    return fetchList();
  });

export const batchUpdateStreamers = createServerFn({ method: 'POST' })
  .validator(validateWith(BatchStreamerRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/streamers/batch', {
      method: 'POST',
      body: JSON.stringify(data),
    });
    return BatchResponseSchema.parse(json);
  });

export const getStreamer = createServerFn({ method: 'GET' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    const json = await fetchBackend(backendPath`/streamers/${id}`);
    return StreamerSchema.parse(json);
  });

export const createStreamer = createServerFn({ method: 'POST' })
  .validator(validateWith(CreateStreamerSchema))
  .handler(async ({ data }) => {
    const payload = {
      ...data,
      streamer_specific_config: data.streamer_specific_config
        ? removeEmpty(data.streamer_specific_config)
        : undefined,
    };
    const json = await fetchBackend('/streamers', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
    return StreamerSchema.parse(json);
  });

export const updateStreamer = createServerFn({ method: 'POST' })
  .validator(
    (d: { id: string; data: z.input<typeof StreamerUpdateSchema> }) => ({
      id: parseInput(PathIdSchema, d.id),
      data: parseInput(StreamerUpdateSchema, d.data),
    }),
  )
  .handler(async ({ data: { id, data } }) => {
    const payload = {
      ...data,
      streamer_specific_config: data.streamer_specific_config
        ? removeEmpty(data.streamer_specific_config)
        : undefined,
    };
    const json = await fetchBackend(backendPath`/streamers/${id}`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
    return StreamerSchema.parse(json);
  });

/** Forgets a streamer's errors, which resumes monitoring and checks it now. */
export const clearStreamerError = createServerFn({ method: 'POST' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    const json = await fetchBackend(backendPath`/streamers/${id}/clear-error`, {
      method: 'POST',
    });
    return StreamerSchema.parse(json);
  });

export const deleteStreamer = createServerFn({ method: 'POST' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    // Stopping a live recording can take the backend about half a minute.
    await fetchBackend(backendPath`/streamers/${id}`, {
      method: 'DELETE',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
    });
  });

export const extractMetadata = createServerFn({ method: 'POST' })
  .validator(validateWith(z.string().refine(isValidStreamerUrl)))
  .handler(async ({ data: url }) => {
    const json = await fetchBackend('/streamers/extract-metadata', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify({ url: normalizeStreamerUrl(url) }),
    });
    return ExtractMetadataResponseSchema.parse(json);
  });

const StreamerCheckHistoryResponseSchema = z.object({
  items: z.array(StreamerCheckHistoryEntrySchema),
});

/**
 * Get the streamer's check-history strip rows.
 * GET /api/streamers/{id}/check-history?limit=N
 *
 * Server returns oldest-first so the UI renders left → right = past → now.
 */
export const getStreamerCheckHistory = createServerFn({ method: 'GET' })
  .validator((d: { id: string; limit?: number }) => ({
    id: parseInput(PathIdSchema, d.id),
    limit: parseInput(z.number().optional(), d.limit),
  }))
  .handler(async ({ data: { id, limit } }) => {
    const params = new URLSearchParams();
    if (typeof limit === 'number') params.set('limit', String(limit));
    const json = await fetchBackend(
      withQuery(backendPath`/streamers/${id}/check-history`, params),
    );
    return StreamerCheckHistoryResponseSchema.parse(json);
  });
