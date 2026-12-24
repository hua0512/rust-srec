import { DanmuStatisticsObjectSchema } from '@/api/schemas';
import type { z } from 'zod';

type DanmuStatistics = z.infer<typeof DanmuStatisticsObjectSchema>;

const UNSET_DANMU_STATISTICS = Object.fromEntries(
  Object.keys(DanmuStatisticsObjectSchema.shape).map((key) => [key, null]),
) as DanmuStatistics;

/**
 * The form value a layer's danmu statistics start from: the stored settings, with every other key
 * present as `null`, which the form schemas drop.
 *
 * The statistics inputs register fields inside this object. A key it lacks would be added when its
 * input renders, and since react-hook-form compares key counts, the form would read as changed from
 * that moment on, including straight after a save.
 *
 * A stored object that leaves `enabled` out collects statistics, so its form value says so.
 */
export function danmuStatisticsFormValue(
  value: DanmuStatistics | null | undefined,
): DanmuStatistics {
  return value
    ? { ...UNSET_DANMU_STATISTICS, ...value, enabled: value.enabled ?? true }
    : { ...UNSET_DANMU_STATISTICS };
}
