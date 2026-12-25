import { EventEmitter } from 'node:events';

import type {
  ActiveRecording,
  BackendState,
  DesktopInitialState,
} from '@bridge';

import type { Host, HostExit, HostHandlers } from './host-process';
import type { HostEvent, HostSettings } from './host-protocol';
import { logProblem } from './log';

/** Waits before the backend is started again after it ended by itself. */
const RESTART_DELAYS_MS = [1_000, 2_000, 4_000];

/** Ends by itself this far apart count as unrelated. */
const CRASH_WINDOW_MS = 5 * 60_000;

/**
 * How long a stopping backend may take. It allows itself a minute for a start
 * that is still going on and another one for the recordings. Ending it earlier
 * would leave the ffmpeg and streamlink it started running.
 */
const STOP_LIMIT_MS = 125_000;

const DEFAULT_SETTINGS: HostSettings = {
  closeToTray: true,
  closeChoiceMade: false,
  minimizeToTray: false,
  hibernateInTray: true,
  setupDone: true,
};

const STARTING: BackendState = {
  phase: 'starting',
  stage: null,
  progress: null,
};

interface BackendEvents {
  /** `state` or `connection` changed. */
  state: [BackendState];
  /** The page has to be loaded again to reach the backend. */
  moved: [];
  /** The backend ended by itself and could not be kept running. */
  gaveUp: [];
  host: [HostEvent];
}

/** What `initial` in the page's bridge says about the backend. */
export type Connection = Omit<DesktopInitialState, 'backend' | 'setupDone'>;

export type StartHost = (port: number, handlers: HostHandlers) => Host;

/**
 * Keeps the backend process running for as long as the app does.
 *
 * A backend that ends by itself is started again on the same port, so an open
 * page keeps its address and its session. One that cannot start is left alone:
 * a full disk or a database in use needs the user.
 */
export class Backend extends EventEmitter<BackendEvents> {
  readonly #startHost: StartHost;
  #host: Host | null = null;
  #state: BackendState = STARTING;
  #connection: Connection | null = null;
  #settings = DEFAULT_SETTINGS;
  #port = 0;
  #crashes: number[] = [];
  /** What the running process records. */
  #recordings: ActiveRecording[] = [];
  /** What processes that ended by themselves recorded, by streamer. */
  #interrupted = new Map<string, ActiveRecording>();
  #restartTimer: NodeJS.Timeout | undefined;
  #closed = false;
  /** Resolves once the running process has ended, while it is being stopped. */
  #stopped: PromiseWithResolvers<void> | null = null;

  constructor(startHost: StartHost) {
    super();
    this.#startHost = startHost;
  }

  get state(): BackendState {
    return this.#state;
  }

  /** `null` until the backend has said where it listens. */
  get connection(): Connection | null {
    return this.#connection;
  }

  get settings(): HostSettings {
    return this.#settings;
  }

  /** Whether the backend answers calls, which it also does after a failed start. */
  get running(): boolean {
    return this.#host !== null;
  }

  get activeRecordings(): number {
    return this.#recordings.length;
  }

  start(): void {
    if (this.#closed) return;
    this.#setState(STARTING);
    this.#launch();
  }

  call(method: string, params?: Record<string, unknown>): Promise<unknown> {
    if (!this.#host) {
      return Promise.reject(new Error('The backend is not running.'));
    }
    return this.#host.call(method, params);
  }

  /** Finishes the recordings and starts the backend again. */
  async restart(): Promise<void> {
    if (this.#stopped) return;
    await this.#stop();
    this.#crashes = [];
    this.#interrupted.clear();
    // The mode or the server may have changed, so the page starts over.
    this.#connection = null;
    this.start();
  }

  /** Finishes the recordings and ends the process for good. */
  async close(): Promise<void> {
    this.#closed = true;
    if (this.#state.phase === 'closing') {
      this.#setState({ ...this.#state, restarting: false });
    }
    await this.#stop();
  }

  async #stop(): Promise<void> {
    clearTimeout(this.#restartTimer);
    const host = this.#host;
    if (!host) return;
    if (!this.#stopped) {
      this.#stopped = Promise.withResolvers();
      this.#setState({
        phase: 'closing',
        restarting: !this.#closed,
        recordings: this.#recordings.map((recording) => ({
          ...recording,
          saved: false,
        })),
      });
      // It may already have ended, which `#onExit` reports.
      host.call('shutdown').catch(() => {});
    }
    const timer = setTimeout(() => {
      logProblem('The backend did not stop in time; ending it');
      host.kill();
    }, STOP_LIMIT_MS);
    await this.#stopped.promise;
    clearTimeout(timer);
  }

  #launch(): void {
    this.#host = this.#startHost(this.#port, {
      onEvent: (event) => this.#onEvent(event),
      onExit: (exit) => this.#onExit(exit),
    });
  }

  #onEvent(event: HostEvent): void {
    switch (event.event) {
      case 'listening': {
        const { url, mode, remoteUrl, savedLocale, settings, notifications } =
          event.payload;
        const { appVersion, previousVersion } = event.payload;
        const previousUrl = this.#connection?.backendUrl;
        this.#settings = settings;
        this.#connection = {
          backendUrl: url,
          backendMode: mode,
          remoteUrl,
          locale: savedLocale,
          notifications,
          appVersion,
          previousVersion,
        };
        if (mode === 'local' && url) this.#port = Number(new URL(url).port);
        if (previousUrl !== url) this.emit('moved');
        break;
      }
      case 'boot':
        // While it is started again, the page keeps showing its content.
        if (this.#state.phase === 'starting') {
          this.#setState({ phase: 'starting', ...event.payload });
        }
        break;
      case 'ready':
        this.#setState({ phase: 'ready' });
        break;
      case 'boot-failed':
        this.#setState({ phase: 'failed', failure: event.payload });
        break;
      case 'tray':
        // Empty as soon as the process begins to stop.
        if (!this.#stopped) this.#recordings = event.payload.streamers;
        break;
      case 'drain':
        this.#onDrain(event.payload.streamers);
        break;
      case 'settings-updated':
        this.#settings = event.payload;
        break;
      case 'notifications-updated':
        if (this.#connection) {
          this.#connection.notifications = event.payload;
        }
        break;
      case 'fatal':
        logProblem('The backend failed:', event.payload.message);
        break;
    }
    this.emit('host', event);
  }

  /** Tells which recordings are finished, given those that are not. */
  #onDrain(unfinished: ActiveRecording[]): void {
    const { restarting, recordings } =
      this.#state.phase === 'closing'
        ? this.#state
        : { restarting: false, recordings: [] };
    const left = new Map(unfinished.map((entry) => [entry.id, entry]));
    const known = recordings.map((recording) => {
      const latest = left.get(recording.id);
      left.delete(recording.id);
      return { ...recording, ...latest, saved: latest === undefined };
    });
    const started = [...left.values()].map((entry) => ({
      ...entry,
      saved: false,
    }));
    this.#setState({
      phase: 'closing',
      restarting,
      recordings: [...known, ...started],
    });
  }

  /** Remembers what a process that is gone had recorded. */
  #keepInterrupted(): void {
    for (const recording of this.#recordings) {
      const earlier = this.#interrupted.get(recording.id);
      this.#interrupted.set(recording.id, {
        ...recording,
        startedAt: earlier?.startedAt ?? recording.startedAt,
        sizeBytes: (earlier?.sizeBytes ?? 0) + recording.sizeBytes,
      });
    }
    this.#recordings = [];
  }

  #onExit(exit: HostExit): void {
    this.#host = null;
    if (this.#stopped) {
      this.#stopped.resolve();
      this.#stopped = null;
      this.#recordings = [];
      return;
    }
    // The page already explains what is wrong.
    if (this.#state.phase === 'failed') return;

    const now = Date.now();
    this.#crashes = this.#crashes.filter((at) => now - at < CRASH_WINDOW_MS);
    if (this.#crashes.length === 0) this.#interrupted.clear();
    this.#keepInterrupted();
    const delay = RESTART_DELAYS_MS[this.#crashes.length];
    this.#crashes.push(now);
    logProblem(exit.reason);

    if (delay === undefined) {
      this.#setState({
        phase: 'stopped',
        since: now,
        details: [exit.reason, exit.log].filter(Boolean).join('\n\n'),
        recordings: [...this.#interrupted.values()],
      });
      this.emit('gaveUp');
      return;
    }
    this.#setState({ phase: 'restarting', attempt: this.#crashes.length });
    this.#restartTimer = setTimeout(() => this.#launch(), delay);
  }

  #setState(state: BackendState): void {
    this.#state = state;
    this.emit('state', state);
  }
}
