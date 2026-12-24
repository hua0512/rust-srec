import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Backend } from './backend';
import type { HostHandlers } from './host-process';
import type { Listening } from './host-protocol';

const LISTENING: Listening = {
  url: 'http://127.0.0.1:4711',
  mode: 'local',
  remoteUrl: null,
  appVersion: '1.0.0',
  savedLocale: null,
  locale: 'en',
  settings: { startMinimized: false, closeToTray: true, minimizeToTray: false },
  notifications: null,
};

/** One start of a pretend backend process. */
interface Run {
  port: number;
  calls: string[];
  killed: boolean;
  handlers: HostHandlers;
  ready(): void;
  /** Ends by itself. */
  crash(): void;
}

describe('Backend', () => {
  let runs: Run[];
  let backend: Backend;
  let moved: number;

  const phase = () => backend.state.phase;
  const latest = () => runs.at(-1)!;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(console, 'error').mockImplementation(() => {});
    runs = [];
    moved = 0;
    backend = new Backend((port, handlers) => {
      const run: Run = {
        port,
        calls: [],
        killed: false,
        handlers,
        ready: () => {
          handlers.onEvent({ event: 'listening', payload: LISTENING });
          handlers.onEvent({ event: 'ready' });
        },
        crash: () => handlers.onExit({ reason: 'killed', log: 'last words' }),
      };
      runs.push(run);
      return {
        call: async (method) => void run.calls.push(method),
        kill: () => {
          run.killed = true;
          run.crash();
        },
      };
    });
    backend.on('moved', () => (moved += 1));
    backend.start();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('starts a backend that ended by itself on the same port', async () => {
    latest().ready();
    expect(phase()).toBe('ready');

    latest().crash();
    expect(phase()).toBe('restarting');
    await vi.advanceTimersByTimeAsync(1_000);
    expect(runs).toHaveLength(2);
    expect(latest().port).toBe(4711);
    // An open page shows its content until then, and keeps its address.
    expect(phase()).toBe('restarting');
    latest().ready();
    expect(phase()).toBe('ready');
    expect(moved).toBe(1);
  });

  it('gives up when the backend keeps ending, until the user starts it', async () => {
    const gaveUp = vi.fn();
    backend.on('gaveUp', gaveUp);
    for (let run = 1; run <= 4; run++) {
      expect(runs).toHaveLength(run);
      latest().ready();
      latest().crash();
      await vi.advanceTimersByTimeAsync(60_000);
    }
    expect(runs).toHaveLength(4);
    expect(gaveUp).toHaveBeenCalledOnce();
    expect(backend.state).toMatchObject({
      phase: 'stopped',
      details: 'killed\n\nlast words',
    });

    await backend.restart();
    latest().ready();
    latest().crash();
    expect(phase()).toBe('restarting');
  });

  it('counts only ends that are close together', async () => {
    for (let run = 1; run <= 8; run++) {
      latest().ready();
      latest().crash();
      await vi.advanceTimersByTimeAsync(6 * 60_000);
    }
    expect(phase()).toBe('restarting');
    expect(runs).toHaveLength(9);
  });

  it('leaves a backend that could not start to the user', async () => {
    const failure = {
      stage: 'database',
      kind: 'database_busy',
      title: '',
      message: '',
      details: '',
    };
    latest().handlers.onEvent({ event: 'boot-failed', payload: failure });
    latest().crash();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(backend.state).toEqual({ phase: 'failed', failure });
    expect(runs).toHaveLength(1);
  });

  it('starts again once the old process has finished its recordings', async () => {
    latest().ready();
    const restarted = backend.restart();
    void backend.restart();
    latest().handlers.onEvent({
      event: 'drain',
      payload: { activeRecordings: 2, streamers: [] },
    });
    expect(backend.state).toEqual({ phase: 'closing', activeRecordings: 2 });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(runs).toHaveLength(1);
    expect(latest().calls).toEqual(['shutdown']);

    latest().crash();
    await restarted;
    expect(runs).toHaveLength(2);
    expect(phase()).toBe('starting');
    // The page has to be loaded again: the mode or the server may have changed.
    latest().ready();
    expect(moved).toBe(2);
  });

  it('starts nothing any more once the app closes', async () => {
    latest().ready();
    latest().crash();
    await backend.close();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(runs).toHaveLength(1);
  });

  it('closes during a restart without starting another backend', async () => {
    latest().ready();
    const restarted = backend.restart();
    const closed = backend.close();
    latest().crash();
    await Promise.all([restarted, closed]);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(runs).toHaveLength(1);
  });

  it('ends a backend that does not stop', async () => {
    latest().ready();
    const closed = backend.close();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(latest().killed).toBe(false);
    await vi.advanceTimersByTimeAsync(10_000);
    await closed;
    expect(latest().killed).toBe(true);
  });
});
