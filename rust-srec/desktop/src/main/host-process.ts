import { spawn, type ChildProcess } from 'node:child_process';
import { createInterface } from 'node:readline';

import { parseHostMessage, type HostEvent } from './host-protocol';
import { logProblem } from './log';

export interface HostExit {
  /** Why the process ended, for the user's bug report. */
  reason: string;
  /** The end of what it logged. */
  log: string;
}

export interface HostLaunch {
  program: string;
  args: string[];
  env: NodeJS.ProcessEnv;
}

export interface HostHandlers {
  onEvent(event: HostEvent): void;
  /** Called once, after the last event. */
  onExit(exit: HostExit): void;
}

interface PendingCall {
  resolve(value: unknown): void;
  reject(error: Error): void;
}

/** What the rest of the app uses of a running backend process. */
export interface Host {
  call(method: string, params?: Record<string, unknown>): Promise<unknown>;
  kill(): void;
}

const LOG_TAIL_LENGTH = 8_000;

/**
 * How long to wait for the last messages after the process has ended. Its
 * children may still hold the pipes open, so they do not always close.
 */
const LAST_OUTPUT_MS = 500;

/** One run of the backend process. */
export class HostProcess implements Host {
  readonly #child: ChildProcess;
  readonly #handlers: HostHandlers;
  readonly #calls = new Map<number, PendingCall>();
  #nextId = 1;
  #log = '';
  #ended = false;

  constructor(launch: HostLaunch, handlers: HostHandlers) {
    this.#handlers = handlers;
    this.#child = spawn(launch.program, launch.args, {
      env: launch.env,
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
      // Electron puts itself in a job object that would end the process
      // together with the app, before it has finished the recordings.
      detached: process.platform === 'win32',
    });

    const { stdin, stdout, stderr } = this.#child;
    if (stdout) {
      createInterface({ input: stdout }).on('line', (line) =>
        this.#receive(line),
      );
    }
    stderr?.setEncoding('utf8').on('data', (text: string) => {
      this.#log = (this.#log + text).slice(-LOG_TAIL_LENGTH);
      if (process.env['RUST_SREC_DESKTOP_VERBOSE']) process.stderr.write(text);
    });
    // Writing to a process that just ended fails here. Its exit is reported
    // below, and the calls it left open are rejected then.
    stdin?.on('error', () => {});

    this.#child.once('error', (error) => this.#end(error.message));
    this.#child.once('exit', (code, signal) => {
      const reason = signal
        ? `The backend process was ended by ${signal}`
        : `The backend process ended with code ${code}`;
      const timer = setTimeout(() => this.#end(reason), LAST_OUTPUT_MS);
      this.#child.once('close', () => {
        clearTimeout(timer);
        this.#end(reason);
      });
    });
  }

  call(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    return new Promise((resolve, reject) => {
      if (this.#ended) {
        reject(new Error('The backend is not running.'));
        return;
      }
      const id = this.#nextId++;
      this.#calls.set(id, { resolve, reject });
      this.#child.stdin?.write(`${JSON.stringify({ id, method, params })}\n`);
    });
  }

  kill(): void {
    this.#child.kill('SIGKILL');
  }

  #receive(line: string): void {
    const message = parseHostMessage(line);
    if (!message) {
      logProblem('Ignored a line that is not a message from the backend');
      return;
    }
    if ('event' in message) {
      this.#handlers.onEvent(message);
      return;
    }
    const call = this.#calls.get(message.id);
    this.#calls.delete(message.id);
    if ('error' in message) call?.reject(new Error(message.error));
    else call?.resolve(message.ok);
  }

  #end(reason: string): void {
    if (this.#ended) return;
    this.#ended = true;
    for (const call of this.#calls.values()) {
      call.reject(new Error('The backend stopped before it answered.'));
    }
    this.#calls.clear();
    this.#handlers.onExit({ reason, log: this.#log.trim() });
  }
}
