import { createServerFn } from '@/server/createServerFn';
import { validateWith } from '../validate';
import { fetchBackend, LONG_BACKEND_TIMEOUT_MS } from '../api';
import { withQuery } from '../backend-path';
import {
  FfmpegCapabilitiesRequestSchema,
  FfmpegCapabilitiesSchema,
  FfmpegPlaybackSchema,
} from '../../api/schemas/ffmpeg';

/**
 * Probe host FFmpeg binary and verified working hardware video encoders
 * (`GET /api/tools/ffmpeg/capabilities`). The backend caches the first probe
 * result unless `refresh: true` is passed.
 */
export const getFfmpegCapabilities = createServerFn({ method: 'GET' })
  .validator(validateWith(FfmpegCapabilitiesRequestSchema.default({})))
  .handler(async ({ data }) => {
    const params = new URLSearchParams();
    if (data.refresh) {
      params.set('refresh', 'true');
    }
    const json = await fetchBackend(
      withQuery('/tools/ffmpeg/capabilities', params),
      {
        timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      },
    );
    return FfmpegCapabilitiesSchema.parse(json);
  });

/**
 * What the player may expect of the server for HEVC video this browser cannot
 * play (`GET /api/tools/ffmpeg/playback`).
 */
export const getFfmpegPlayback = createServerFn({ method: 'GET' }).handler(
  async () =>
    FfmpegPlaybackSchema.parse(
      await fetchBackend('/tools/ffmpeg/playback', {
        timeoutMs: LONG_BACKEND_TIMEOUT_MS,
      }),
    ),
);
