import { z } from 'zod';

// Mirrors the DTOs in `srec-api/src/api/routes/aliyunpan.rs` (mounted at
// `/api/tools/aliyunpan`).

export const AliyunPanToolRequestSchema = z.object({
  binary_path: z.string().optional(),
  config_dir: z.string().optional(),
});

export const AliyunPanDriveInfoSchema = z.object({
  drive_id: z.string(),
  drive_name: z.string(),
  drive_tag: z.string(),
});

export type AliyunPanDriveInfo = z.infer<typeof AliyunPanDriveInfoSchema>;

export const AliyunPanStatusResponseSchema = z.object({
  resolved_binary_path: z.string(),
  binary_ok: z.boolean(),
  version: z.string().nullable().optional(),
  busy: z.boolean().default(false),
  logged_in: z.boolean(),
  user_id: z.string().nullable().optional(),
  nickname: z.string().nullable().optional(),
  active_drive_id: z.string().nullable().optional(),
  active_drive_name: z.string().nullable().optional(),
  drives: z.array(AliyunPanDriveInfoSchema).default([]),
  quota_used_bytes: z.number().nullable().optional(),
  quota_total_bytes: z.number().nullable().optional(),
  quota_error: z.string().nullable().optional(),
  detail: z.string().nullable().optional(),
});

export type AliyunPanStatusResponse = z.infer<
  typeof AliyunPanStatusResponseSchema
>;

export const AliyunPanLoginStartResponseSchema = z.object({
  session_id: z.string(),
  auth_url: z.string(),
  expires_at_ms: z.number(),
});

export type AliyunPanLoginStartResponse = z.infer<
  typeof AliyunPanLoginStartResponseSchema
>;

export const AliyunPanLoginSessionRequestSchema = z.object({
  session_id: z.string().min(1),
});

export const AliyunPanLoginCompleteResponseSchema = z.object({
  success: z.boolean(),
  user_id: z.string().nullable().optional(),
  nickname: z.string().nullable().optional(),
  active_drive_id: z.string().nullable().optional(),
  drives: z.array(AliyunPanDriveInfoSchema).default([]),
  message: z.string(),
});

export const AliyunPanLoginCancelResponseSchema = z.object({
  cancelled: z.boolean(),
});

export const AliyunPanSwitchDriveRequestSchema = z.object({
  binary_path: z.string().optional(),
  config_dir: z.string().optional(),
  drive_id: z.string().min(1),
});

export const AliyunPanSwitchDriveResponseSchema = z.object({
  success: z.boolean(),
  active_drive_id: z.string().nullable().optional(),
  active_drive_name: z.string().nullable().optional(),
  message: z.string(),
});

export const AliyunPanLogoutResponseSchema = z.object({
  success: z.boolean(),
  message: z.string(),
});
