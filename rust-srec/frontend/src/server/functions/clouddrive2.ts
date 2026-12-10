import { createServerFn } from '@/server/createServerFn';
import { validateWith } from '../validate';
import { fetchBackend, LONG_BACKEND_TIMEOUT_MS } from '../api';
import {
  CloudDrive2ConnectRequestSchema,
  CloudDrive2StatusResponseSchema,
} from '../../api/schemas/clouddrive2';

/**
 * CloudDrive2 connection API (backend routes are mounted under
 * `/api/tools/clouddrive2`). The backend keeps one connection for every
 * CloudDrive2 upload step and checks it against CloudDrive2 on `status` and
 * `connect`, bounding each CloudDrive2 call at 8 s, so those two use the long
 * timeout.
 */

export const getCloudDrive2Status = createServerFn({ method: 'POST' }).handler(
  async () => {
    const json = await fetchBackend('/tools/clouddrive2/status', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
    });
    return CloudDrive2StatusResponseSchema.parse(json);
  },
);

/** Saves the connection only after CloudDrive2 answered and accepted the token. */
export const connectCloudDrive2 = createServerFn({ method: 'POST' })
  .validator(validateWith(CloudDrive2ConnectRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/clouddrive2/connect', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return CloudDrive2StatusResponseSchema.parse(json);
  });

export const disconnectCloudDrive2 = createServerFn({ method: 'POST' }).handler(
  async () => {
    const json = await fetchBackend('/tools/clouddrive2/disconnect', {
      method: 'POST',
    });
    return CloudDrive2StatusResponseSchema.parse(json);
  },
);
