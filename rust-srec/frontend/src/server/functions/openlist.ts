import { createServerFn } from '@/server/createServerFn';
import { validateWith } from '../validate';
import { fetchBackend } from '../api';
import {
  OpenListConnectRequestSchema,
  OpenListStatusResponseSchema,
} from '../../api/schemas/openlist';

/**
 * AList/OpenList connection API (backend routes are mounted under
 * `/api/tools/openlist`). The backend keeps one connection, which every STRM
 * step signs its links to that server with.
 */

export const getOpenListStatus = createServerFn({ method: 'POST' }).handler(
  async () => {
    const json = await fetchBackend('/tools/openlist/status', {
      method: 'POST',
    });
    return OpenListStatusResponseSchema.parse(json);
  },
);

/** Saves the connection only after the server confirmed the token. */
export const connectOpenList = createServerFn({ method: 'POST' })
  .validator(validateWith(OpenListConnectRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/openlist/connect', {
      method: 'POST',
      body: JSON.stringify(data),
    });
    return OpenListStatusResponseSchema.parse(json);
  });

export const disconnectOpenList = createServerFn({ method: 'POST' }).handler(
  async () => {
    const json = await fetchBackend('/tools/openlist/disconnect', {
      method: 'POST',
    });
    return OpenListStatusResponseSchema.parse(json);
  },
);
