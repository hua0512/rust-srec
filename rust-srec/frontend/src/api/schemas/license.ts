import { z } from 'zod';

export const LicenseStateSchema = z.enum([
  'active',
  'updates_expired',
  'revoked',
  'invalid',
  'none',
]);
export type LicenseState = z.infer<typeof LicenseStateSchema>;

export const LicenseSourceSchema = z.enum(['env', 'file', 'none']);
export type LicenseSource = z.infer<typeof LicenseSourceSchema>;

export const LicenseNetworkRouteSchema = z.enum(['auto', 'global', 'asia']);
export type LicenseNetworkRoute = z.infer<typeof LicenseNetworkRouteSchema>;

export const LicenseStatusSchema = z.object({
  status: LicenseStateSchema,
  plan: z.string().nullable().optional(),
  features: z.array(z.string()).default([]),
  updates_until: z.number().nullable().optional(),
  expires_at: z.number().nullable().optional(),
  refreshed_at: z.number().nullable().optional(),
  source: LicenseSourceSchema.nullable().optional(),
  license_id: z.string().nullable().optional(),
  network_route: LicenseNetworkRouteSchema.nullable().optional(),
  offline: z.boolean().default(false),
});
export type LicenseStatus = z.infer<typeof LicenseStatusSchema>;

export const UpdateLicenseRequestSchema = z
  .object({
    token: z.string().trim().min(1).optional(),
    network_route: LicenseNetworkRouteSchema.optional(),
  })
  .refine(
    (data) => data.token !== undefined || data.network_route !== undefined,
    { message: 'Provide a license token or network route' },
  );
export type UpdateLicenseRequest = z.infer<typeof UpdateLicenseRequestSchema>;
