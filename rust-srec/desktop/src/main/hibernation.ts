/** How long the window stays in the tray before its page is released. */
export const HIBERNATE_AFTER_MS = 5 * 60_000;

/** When to ask again after something stood in the way, or nobody answered. */
export const RETRY_MS = 60_000;

export interface HibernationOptions {
  /** Whether the window waits in the tray and the user wants it released. */
  waiting(): boolean;
  /** Whether nothing outside of the page needs it now. */
  free(): boolean;
  /** Asks the page whether it can go. `answer` takes the reply. */
  ask(id: number): void;
  release(): void;
}

/**
 * Releases the page of a window that has been in the tray for a while. Its
 * process takes more memory than the rest of the app.
 *
 * Only a page that says so is released: one that is loading, has crashed or
 * shows something else than the app's pages does not answer.
 */
export class Hibernation {
  readonly #options: HibernationOptions;
  #timer: NodeJS.Timeout | undefined;
  /** The question the page has not answered yet. */
  #question: number | null = null;
  #lastQuestion = 0;

  constructor(options: HibernationOptions) {
    this.#options = options;
  }

  /** To be called whenever `waiting` may have changed, also by `release`. */
  update(): void {
    if (!this.#options.waiting()) {
      clearTimeout(this.#timer);
      this.#timer = undefined;
      this.#question = null;
    } else if (this.#timer === undefined) {
      this.#schedule(HIBERNATE_AFTER_MS);
    }
  }

  answer(id: number, idle: boolean): void {
    // The window may have been opened, or even hidden again, since then.
    if (id !== this.#question) return;
    this.#question = null;
    if (!idle || !this.#options.waiting() || !this.#options.free()) return;
    this.#options.release();
  }

  #schedule(delay: number): void {
    this.#timer = setTimeout(() => this.#attempt(), delay);
  }

  #attempt(): void {
    this.#schedule(RETRY_MS);
    this.#question = null;
    if (!this.#options.free()) return;
    this.#question = ++this.#lastQuestion;
    this.#options.ask(this.#question);
  }
}
