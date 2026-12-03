import { createServerFn } from '@/server/createServerFn';
import { validateWith } from '../validate';
import { fetchBackend } from '../api';
import {
  LicenseStatusSchema,
  UpdateLicenseRequestSchema,
} from '@/api/schemas/license';

/** Read the backend's current license status (`GET /api/license`). */
export const getLicenseStatus = createServerFn({ method: 'GET' }).handler(
  async () => {
    const json = await fetchBackend('/license');
    return LicenseStatusSchema.parse(json);
  },
);

/** Activate/replace a license token or update the verification network route (`PUT /api/license`). */
export const updateLicense = createServerFn({ method: 'POST' })
  .validator(validateWith(UpdateLicenseRequestSchema))
  .handler(async ({ data }) => {
    const json = await fetchBackend('/license', {
      method: 'PUT',
      body: JSON.stringify(data),
    });
    return LicenseStatusSchema.parse(json);
  });

/** Remove the stored license (`DELETE /api/license`). */
export const deleteLicense = createServerFn({ method: 'POST' }).handler(
  async () => {
    const json = await fetchBackend('/license', {
      method: 'DELETE',
    });
    return LicenseStatusSchema.parse(json);
  },
);
