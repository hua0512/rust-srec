import { z } from 'zod';

import {
  PRIORITY_LOW,
  PRIORITY_NORMAL,
  PRIORITY_HIGH,
  PRIORITY_CRITICAL,
} from '@/lib/priority';

import {
  desktopInitialState,
  invokeDesktop,
  isDesktopRuntime,
  onDesktopEvent,
} from './bridge';

// Accepts integer (new) or legacy string ("low"/"normal"/"high"/"critical").
export const DesktopNotificationMinPrioritySchema = z
  .union([z.number().int().min(0).max(10), z.string()])
  .transform((v) => {
    if (typeof v === 'number') return v;
    switch (v.trim().toLowerCase()) {
      case 'low':
        return PRIORITY_LOW;
      case 'normal':
        return PRIORITY_NORMAL;
      case 'high':
        return PRIORITY_HIGH;
      case 'critical':
        return PRIORITY_CRITICAL;
      default:
        return PRIORITY_NORMAL;
    }
  });

export const DesktopNotificationConfigSchema = z.object({
  enabled: z.boolean(),
  minPriority: DesktopNotificationMinPrioritySchema,
  eventTypes: z.array(z.string()),
});

export type DesktopNotificationConfig = z.infer<
  typeof DesktopNotificationConfigSchema
>;

// Follows the changes, for a component that mounts after one.
let latest = desktopInitialState()?.notifications;
onDesktopEvent('notifications-updated', (payload) => {
  latest = payload;
});

export function readDesktopNotificationsConfig(): DesktopNotificationConfig | null {
  const parsed = DesktopNotificationConfigSchema.safeParse(latest);
  return parsed.success ? parsed.data : null;
}

export function onDesktopNotificationsConfig(
  onUpdate: (config: DesktopNotificationConfig) => void,
): () => void {
  return onDesktopEvent('notifications-updated', (payload) => {
    const parsed = DesktopNotificationConfigSchema.safeParse(payload);
    if (parsed.success) onUpdate(parsed.data);
  });
}

export async function setDesktopNotificationsConfig(
  config: DesktopNotificationConfig,
): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invokeDesktop('set_desktop_notifications', { config });
}

export async function testDesktopNotifications(): Promise<void> {
  if (!isDesktopRuntime()) return;
  await invokeDesktop('test_desktop_notifications');
}
