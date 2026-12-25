import { Notification } from 'electron';

import type { OpenTarget } from '@bridge';

import type { HostNotification } from './host-protocol';
import { logProblem } from './log';

/** Kept until they are gone: a click on a collected one would do nothing. */
const shown = new Set<Notification>();

/**
 * `onFailure` is called where Electron cannot show it, for example in an app
 * for macOS that is not signed by a developer.
 */
export function showNotification(
  { title, body, streamerId, sessionId }: HostNotification,
  onClick: (target: OpenTarget) => void,
  onFailure: () => void,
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
    onFailure();
  });
  shown.add(notification);
  notification.show();
}
