import { z } from 'zod';

// Mirrors the DTOs in `srec-api/src/api/routes/openlist.rs` (mounted at
// `/api/tools/openlist`). No response carries the API token.

export const OpenListStatusResponseSchema = z.object({
  configured: z.boolean(),
  server_url: z.string().nullable().optional(),
  state: z
    .enum(['connected', 'unreachable', 'token_rejected'])
    .nullable()
    .optional(),
  // Why the server is unreachable.
  error: z.string().nullable().optional(),
});

export type OpenListStatusResponse = z.infer<
  typeof OpenListStatusResponseSchema
>;

export const OpenListConnectRequestSchema = z.object({
  server_url: z.string(),
  api_token: z.string(),
});
