import { Notification } from 'electron';

import type { HostNotification } from './host-protocol';

export interface NotificationTarget {
  streamerId: string | null;
  sessionId: string | null;
}

/** Kept until they are gone: a click on a collected one would do nothing. */
const shown = new Set<Notification>();

export function showNotification(
  { title, body, streamerId, sessionId }: HostNotification,
  onClick: (target: NotificationTarget) => void,
): void {
  const notification = new Notification({ title, body });
  const forget = () => shown.delete(notification);
  notification.on('click', () => {
    forget();
    onClick({ streamerId, sessionId });
  });
  notification.on('close', forget);
  notification.on('failed', (_event, error) => {
    forget();
    console.warn('Failed to show a notification:', error);
  });
  shown.add(notification);
  notification.show();
}
