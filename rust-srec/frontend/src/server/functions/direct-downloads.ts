import { createServerFn } from '@/server/createServerFn';
import { fetchBackend, PLATFORM_BACKEND_TIMEOUT_MS } from '../api';
import {
  backendPath,
  PageSchema,
  PathIdSchema,
  setPagination,
  withQuery,
} from '../backend-path';
import { validateWith } from '../validate';
import {
  BatchCreateDirectDownloadRequestSchema,
  BatchCreateDirectDownloadResponseSchema,
  CreateDirectDownloadRequestSchema,
  DeleteDirectDownloadResponseSchema,
  DirectDownloadListResponseSchema,
  DirectDownloadSchema,
  DirectDownloadStatsSchema,
  DirectDownloadStatusSchema,
  ProbeDirectDownloadRequestSchema,
  ProbeDirectDownloadResponseSchema,
  RetryDirectDownloadRequestSchema,
  type BatchCreateDirectDownloadRequest,
  type CreateDirectDownloadRequest,
  type ProbeDirectDownloadRequest,
  type RetryDirectDownloadRequest,
} from '../../api/schemas';
import { z } from 'zod';

const ListDirectDownloadsParamsSchema = PageSchema.extend({
  status: DirectDownloadStatusSchema.optional(),
  search: z.string().optional(),
});
export type ListDirectDownloadsParams = z.infer<
  typeof ListDirectDownloadsParamsSchema
>;

export const listDirectDownloads = createServerFn({ method: 'GET' })
  .validator(validateWith(ListDirectDownloadsParamsSchema.default({})))
  .handler(async ({ data }) => {
    const params = new URLSearchParams();
    if (data.status) params.set('status', data.status);
    if (data.search) params.set('search', data.search);
    setPagination(params, data);
    const json = await fetchBackend(withQuery('/direct-downloads', params));
    return DirectDownloadListResponseSchema.parse(json);
  });

export const getDirectDownload = createServerFn({ method: 'GET' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    const json = await fetchBackend(backendPath`/direct-downloads/${id}`);
    return DirectDownloadSchema.parse(json);
  });

export const getDirectDownloadStats = createServerFn({ method: 'GET' }).handler(
  async () => {
    const json = await fetchBackend('/direct-downloads/stats');
    return DirectDownloadStatsSchema.parse(json);
  },
);

export const probeDirectDownload = createServerFn({ method: 'POST' })
  .validator(validateWith(ProbeDirectDownloadRequestSchema))
  .handler(async ({ data }: { data: ProbeDirectDownloadRequest }) => {
    const json = await fetchBackend('/direct-downloads/probe', {
      method: 'POST',
      timeoutMs: PLATFORM_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return ProbeDirectDownloadResponseSchema.parse(json);
  });

export const createDirectDownload = createServerFn({ method: 'POST' })
  .validator(validateWith(CreateDirectDownloadRequestSchema))
  .handler(async ({ data }: { data: CreateDirectDownloadRequest }) => {
    const json = await fetchBackend('/direct-downloads', {
      method: 'POST',
      body: JSON.stringify(data),
    });
    return DirectDownloadSchema.parse(json);
  });

export const createDirectDownloadsBatch = createServerFn({ method: 'POST' })
  .validator(validateWith(BatchCreateDirectDownloadRequestSchema))
  .handler(async ({ data }: { data: BatchCreateDirectDownloadRequest }) => {
    const json = await fetchBackend('/direct-downloads/batch', {
      method: 'POST',
      body: JSON.stringify(data),
    });
    return BatchCreateDirectDownloadResponseSchema.parse(json);
  });

export const cancelDirectDownload = createServerFn({ method: 'POST' })
  .validator(validateWith(PathIdSchema))
  .handler(async ({ data: id }) => {
    const json = await fetchBackend(
      backendPath`/direct-downloads/${id}/cancel`,
      { method: 'POST' },
    );
    return DirectDownloadSchema.parse(json);
  });

const RetryDirectDownloadInputSchema = z.object({
  id: PathIdSchema,
  body: RetryDirectDownloadRequestSchema.default({}),
});

export const retryDirectDownload = createServerFn({ method: 'POST' })
  .validator(validateWith(RetryDirectDownloadInputSchema))
  .handler(
    async ({
      data,
    }: {
      data: { id: string; body: RetryDirectDownloadRequest };
    }) => {
      const json = await fetchBackend(
        backendPath`/direct-downloads/${data.id}/retry`,
        {
          method: 'POST',
          body: JSON.stringify(data.body),
        },
      );
      return DirectDownloadSchema.parse(json);
    },
  );

const DeleteDirectDownloadInputSchema = z.object({
  id: PathIdSchema,
  delete_files: z.boolean().default(false),
});

export const deleteDirectDownload = createServerFn({ method: 'POST' })
  .validator(validateWith(DeleteDirectDownloadInputSchema))
  .handler(async ({ data }) => {
    const params = new URLSearchParams();
    if (data.delete_files) params.set('delete_files', 'true');
    const json = await fetchBackend(
      withQuery(backendPath`/direct-downloads/${data.id}`, params),
      { method: 'DELETE' },
    );
    return DeleteDirectDownloadResponseSchema.parse(json);
  });
