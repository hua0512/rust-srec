import { holdPageWhile } from '@/lib/page-hold';
import { isDesktopBuild } from '@/utils/desktop';

import type {
  BackendState,
  DesktopBridge,
  DesktopCommand,
  DesktopEvent,
  DesktopInitialState,
} from './bridge-types';

declare global {
  // Set by the desktop shell before the page loads; absent on the web.
  var rustSrecDesktop: DesktopBridge | undefined;
}

/**
 * The desktop shell, or `undefined` on the web and when the desktop build is
 * opened in a browser. Web builds drop the code behind it.
 */
function desktopBridge(): DesktopBridge | undefined {
  return isDesktopBuild() ? globalThis.rustSrecDesktop : undefined;
}

export function isDesktopRuntime(): boolean {
  return desktopBridge() !== undefined;
}

export function desktopInitialState(): DesktopInitialState | undefined {
  return desktopBridge()?.initial;
}

export function desktopBackendState(): BackendState | undefined {
  return desktopBridge()?.backendState();
}

/** Runs a command of the desktop shell. Rejects outside the desktop app. */
export async function invokeDesktop(
  command: DesktopCommand,
  args?: Record<string, unknown>,
): Promise<unknown> {
  const bridge = desktopBridge();
  if (!bridge) throw new Error('Only available in the desktop app.');
  return await holdPageWhile(bridge.invoke(command, args));
}

/** Subscribes to the desktop shell. Does nothing outside the desktop app. */
export function onDesktopEvent(
  event: DesktopEvent,
  handler: (payload: unknown) => void,
): () => void {
  return desktopBridge()?.on(event, handler) ?? (() => {});
}
