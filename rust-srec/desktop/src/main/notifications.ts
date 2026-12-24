import { Notification } from 'electron';

import type { OpenTarget } from '@bridge';

import type { HostNotification } from './host-protocol';
import { logProblem } from './log';

/** Kept until they are gone: a click on a collected one would do nothing. */
const shown = new Set<Notification>();

export function showNotification(
  { title, body, streamerId, sessionId }: HostNotification,
  onClick: (target: OpenTarget) => void,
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
    logProblem('Failed to show a notification:', error);
  });
  shown.add(notification);
  notification.show();
}
