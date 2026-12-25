import { useSyncExternalStore } from 'react';

import { desktopBackendState, onDesktopEvent } from './bridge';
import type { BackendState } from './bridge-types';

// The bridge hands out a new copy on every read, so the page keeps one that
// stays the same object until the state changes.
let current: BackendState = desktopBackendState() ?? { phase: 'ready' };
const listeners = new Set<() => void>();

onDesktopEvent('backend-state', (payload) => {
  current = payload as BackendState;
  for (const listener of listeners) listener();
});

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** What the backend process is doing. Always ready outside the desktop app. */
export function useBackendState(): BackendState {
  return useSyncExternalStore(subscribe, () => current);
}
