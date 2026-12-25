import { z } from 'zod';

// Mirrors `FfmpegCapabilitiesResponse` in `src/api/routes/ffmpeg.rs`
// (mounted at `/api/tools/ffmpeg/capabilities`).

export const FfmpegCapabilitiesRequestSchema = z.object({
  refresh: z.boolean().optional(),
});

export const FfmpegCapabilitiesSchema = z.object({
  ffmpeg_path: z.string(),
  available: z.boolean(),
  version: z.string().nullable().optional(),
  software_encoders: z.array(z.string()).default([]),
  hardware_accelerators: z.array(z.string()).default([]),
  hardware_encoders: z.array(z.string()).default([]),
  dri_devices: z.array(z.string()).default([]),
});
export type FfmpegCapabilities = z.infer<typeof FfmpegCapabilitiesSchema>;

export const FfmpegConversionUnavailableSchema = z.object({
  reason: z.enum([
    'ffmpeg_missing',
    'ffmpeg_too_old',
    'hevc_decoder_missing',
    'h264_encoder_missing',
  ]),
  /** The oldest release that would do, for `ffmpeg_too_old`. */
  required_version: z.string().nullable(),
});
export type FfmpegConversionUnavailable = z.infer<
  typeof FfmpegConversionUnavailableSchema
>;

/** Mirrors `FfmpegPlaybackResponse`: whether HEVC can be converted to play it. */
export const FfmpegPlaybackSchema = z.object({
  version: z.string().nullable(),
  encoder: z.string().nullable(),
  unavailable: FfmpegConversionUnavailableSchema.nullable(),
  flv_unavailable: FfmpegConversionUnavailableSchema.nullable(),
});

/** The error of a conversion that FFmpeg cannot do. */
export const FfmpegConversionErrorSchema = z.object({
  details: FfmpegConversionUnavailableSchema,
});
