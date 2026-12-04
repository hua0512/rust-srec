import { z } from 'zod';
import { createServerFn } from '@/server/createServerFn';
import { validateWith } from '../validate';
import { fetchBackend, LONG_BACKEND_TIMEOUT_MS } from '../api';
import { backendPath, PathIdSchema } from '../backend-path';
import {
  CloudBackupListResponseSchema,
  CloudBackupStatusSchema,
  CreateCloudBackupRequestSchema,
  DeleteCloudBackupResponseSchema,
  ImportResultSchema,
  RestoreCloudBackupBodySchema,
  RotateCloudBackupPassphraseRequestSchema,
  RotateCloudBackupPassphraseResponseSchema,
  SetupCloudBackupRequestSchema,
  SetupCloudBackupResponseSchema,
  UpdateCloudBackupSettingsRequestSchema,
  UploadedCloudBackupSchema,
} from '@/api/schemas/cloud-backup';

const RestoreCloudBackupInputSchema = RestoreCloudBackupBodySchema.extend({
  id: PathIdSchema,
});

/** Read local cloud backup configuration and scheduler state (`GET /api/cloud-backups/status`). */
export const getCloudBackupStatus = createServerFn({ method: 'GET' }).handler(
  async () => {
    const json = await fetchBackend('/cloud-backups/status');
    return CloudBackupStatusSchema.parse(json);
  },
);

/** Update automatic backup schedule or device label (`PATCH /api/cloud-backups/settings`). */
export const updateCloudBackupSettings = createServerFn({ method: 'POST' })
  .validator(validateWith(UpdateCloudBackupSettingsRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/cloud-backups/settings', {
      method: 'PATCH',
      body: JSON.stringify(data),
    });
    return CloudBackupStatusSchema.parse(json);
  });

/** Create a new backup encryption key or unlock an existing one (`POST /api/cloud-backups/setup`). */
export const setupCloudBackup = createServerFn({ method: 'POST' })
  .validator(validateWith(SetupCloudBackupRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/cloud-backups/setup', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return SetupCloudBackupResponseSchema.parse(json);
  });

/** Rotate the sync passphrase wrapping the existing encryption key (`POST /api/cloud-backups/passphrase`). */
export const rotateCloudBackupPassphrase = createServerFn({ method: 'POST' })
  .validator(validateWith(RotateCloudBackupPassphraseRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/cloud-backups/passphrase', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return RotateCloudBackupPassphraseResponseSchema.parse(json);
  });

/** List encrypted cloud backup versions and storage quota (`GET /api/cloud-backups`). */
export const listCloudBackups = createServerFn({ method: 'GET' }).handler(
  async () => {
    const json = await fetchBackend('/cloud-backups', {
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
    });
    return CloudBackupListResponseSchema.parse(json);
  },
);

/** Upload a new encrypted configuration snapshot (`POST /api/cloud-backups`). */
export const createCloudBackup = createServerFn({ method: 'POST' })
  .validator(validateWith(CreateCloudBackupRequestSchema.optional()))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/cloud-backups', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data ?? {}),
    });
    return UploadedCloudBackupSchema.parse(json);
  });

/** Download, decrypt, and restore a cloud backup version (`POST /api/cloud-backups/{id}/restore`). */
export const restoreCloudBackup = createServerFn({ method: 'POST' })
  .validator(validateWith(RestoreCloudBackupInputSchema))
  .handler(async ({ data }) => {
    const { id, ...body } = data;
    const json = await fetchBackend(backendPath`/cloud-backups/${id}/restore`, {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(body),
    });
    return ImportResultSchema.parse(json);
  });

/** Permanently delete a cloud backup version (`DELETE /api/cloud-backups/{id}`). */
export const deleteCloudBackup = createServerFn({ method: 'POST' })
  .validator(validateWith(z.object({ id: PathIdSchema })))
  .handler(async ({ data }) => {
    const json = await fetchBackend(backendPath`/cloud-backups/${data.id}`, {
      method: 'DELETE',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
    });
    return DeleteCloudBackupResponseSchema.parse(json);
  });
