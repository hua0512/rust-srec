import { FfmpegConversionErrorSchema } from '@/api/schemas/ffmpeg';
import type { FfmpegConversionUnavailable } from '@/api/schemas/ffmpeg';
import { getFfmpegPlayback } from '@/server/functions/ffmpeg';
import type { PlaybackError } from './playback-state';

export interface ConversionFailure {
  error: PlaybackError;
  /** The oldest FFmpeg release that would do. */
  requiredFfmpeg?: string | null;
}

const unavailableErrors = {
  ffmpeg_missing: 'hevcFfmpegMissing',
  ffmpeg_too_old: 'hevcFfmpegTooOld',
  hevc_decoder_missing: 'hevcDecoderMissing',
  h264_encoder_missing: 'hevcEncoderMissing',
} satisfies Record<FfmpegConversionUnavailable['reason'], PlaybackError>;

/**
 * Why the server did not convert a video, from the status it answered with, or
 * `null` when the status is not about the conversion. `body` is the answer
 * itself, for players that hand it out.
 */
export async function explainConversionFailure(
  status: number | undefined,
  body?: string,
): Promise<ConversionFailure | null> {
  if (status === 503) return { error: 'conversionBusy' };
  if (status === 500) return { error: 'conversionFailed' };
  if (status !== 501) return null;
  const unavailable =
    readUnavailable(body) ??
    (await getFfmpegPlayback().catch(() => null))?.flv_unavailable;
  // FFmpeg may have been installed since the server answered.
  if (!unavailable) return { error: 'conversionFailed' };
  return {
    error: unavailableErrors[unavailable.reason],
    requiredFfmpeg: unavailable.required_version,
  };
}

function readUnavailable(
  body: string | undefined,
): FfmpegConversionUnavailable | undefined {
  if (!body) return undefined;
  try {
    return FfmpegConversionErrorSchema.parse(JSON.parse(body)).details;
  } catch {
    return undefined;
  }
}
