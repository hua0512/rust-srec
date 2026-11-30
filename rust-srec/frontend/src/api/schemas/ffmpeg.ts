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
