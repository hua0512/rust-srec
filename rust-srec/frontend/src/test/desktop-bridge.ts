import type {
  DesktopBridge,
  DesktopEvent,
  DesktopInitialState,
} from '@/desktop/bridge-types';

/**
 * Puts a desktop shell around the page. It counts only in tests that also mock
 * `@/utils/desktop` as the desktop build, and `vi.unstubAllGlobals()` removes
 * it.
 */
export function stubDesktopBridge(initial: Partial<DesktopInitialState> = {}) {
  const handlers = new Map<DesktopEvent, Set<(payload: unknown) => void>>();
  const invoke = vi.fn<DesktopBridge['invoke']>(async () => null);
  const state: DesktopInitialState = {
    backendUrl: 'http://127.0.0.1:12555',
    backendMode: 'local',
    remoteUrl: null,
    locale: null,
    notifications: null,
    appVersion: '1.0.0',
    previousVersion: null,
    setupDone: true,
    backend: { phase: 'ready' },
    ...initial,
  };
  const bridge: DesktopBridge = {
    initial: state,
    backendState: () => state.backend,
    invoke,
    on: (event, handler) => {
      const subscribed = handlers.get(event) ?? new Set();
      handlers.set(event, subscribed.add(handler));
      return () => subscribed.delete(handler);
    },
  };
  vi.stubGlobal('rustSrecDesktop', bridge);
  return {
    invoke,
    listens: (event: DesktopEvent) => (handlers.get(event)?.size ?? 0) > 0,
    emit: (event: DesktopEvent, payload?: unknown) => {
      for (const handler of handlers.get(event) ?? []) handler(payload);
    },
  };
}
