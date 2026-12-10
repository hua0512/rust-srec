import { z } from 'zod';

// Mirrors the DTOs in `srec-api/src/api/routes/clouddrive2.rs` (mounted at
// `/api/tools/clouddrive2`). No response carries the API token.

export const CloudDrive2ConnectionStatusSchema = z.object({
  reachable: z.boolean(),
  error: z.string().nullable().optional(),
  server_ready: z.boolean(),
  cd2_logged_in: z.boolean(),
  cd2_user: z.string().nullable().optional(),
  token_accepted: z.boolean(),
  token_name: z.string().nullable().optional(),
  // `/` when the token is not confined to a folder; absent when CloudDrive2
  // did not describe the token.
  token_root_dir: z.string().nullable().optional(),
  // Absent for a described token that never expires.
  token_expires_in_secs: z.number().nullable().optional(),
  permissions_known: z.boolean(),
  missing_permissions: z.array(z.string()).default([]),
});

export type CloudDrive2ConnectionStatus = z.infer<
  typeof CloudDrive2ConnectionStatusSchema
>;

export const CloudDrive2StatusResponseSchema = z.object({
  configured: z.boolean(),
  server_url: z.string().nullable().optional(),
  status: CloudDrive2ConnectionStatusSchema.nullable().optional(),
});

export type CloudDrive2StatusResponse = z.infer<
  typeof CloudDrive2StatusResponseSchema
>;

export const CloudDrive2ConnectRequestSchema = z.object({
  server_url: z.string(),
  api_token: z.string(),
});
