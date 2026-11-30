import { createServerFn } from '@/server/createServerFn';
import { validateWith } from '../validate';
import { fetchBackend, LONG_BACKEND_TIMEOUT_MS } from '../api';
import {
  AliyunPanLoginCancelResponseSchema,
  AliyunPanLoginCompleteResponseSchema,
  AliyunPanLoginSessionRequestSchema,
  AliyunPanLoginStartResponseSchema,
  AliyunPanLogoutResponseSchema,
  AliyunPanStatusResponseSchema,
  AliyunPanSwitchDriveRequestSchema,
  AliyunPanSwitchDriveResponseSchema,
  AliyunPanToolRequestSchema,
} from '../../api/schemas/aliyunpan';

/**
 * Aliyunpan tool API (backend routes are mounted under `/api/tools/aliyunpan`).
 */

export const getAliyunPanStatus = createServerFn({ method: 'POST' })
  .validator(validateWith(AliyunPanToolRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/aliyunpan/status', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return AliyunPanStatusResponseSchema.parse(json);
  });

export const startAliyunPanLogin = createServerFn({ method: 'POST' })
  .validator(validateWith(AliyunPanToolRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/aliyunpan/login/start', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return AliyunPanLoginStartResponseSchema.parse(json);
  });

export const completeAliyunPanLogin = createServerFn({ method: 'POST' })
  .validator(validateWith(AliyunPanLoginSessionRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/aliyunpan/login/complete', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return AliyunPanLoginCompleteResponseSchema.parse(json);
  });

export const cancelAliyunPanLogin = createServerFn({ method: 'POST' })
  .validator(validateWith(AliyunPanLoginSessionRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/aliyunpan/login/cancel', {
      method: 'POST',
      body: JSON.stringify(data),
    });
    return AliyunPanLoginCancelResponseSchema.parse(json);
  });

export const switchAliyunPanDrive = createServerFn({ method: 'POST' })
  .validator(validateWith(AliyunPanSwitchDriveRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/aliyunpan/drive', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return AliyunPanSwitchDriveResponseSchema.parse(json);
  });

export const aliyunPanLogout = createServerFn({ method: 'POST' })
  .validator(validateWith(AliyunPanToolRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/tools/aliyunpan/logout', {
      method: 'POST',
      timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      body: JSON.stringify(data),
    });
    return AliyunPanLogoutResponseSchema.parse(json);
  });
