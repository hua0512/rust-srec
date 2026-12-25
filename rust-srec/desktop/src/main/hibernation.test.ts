import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { Hibernation, HIBERNATE_AFTER_MS, RETRY_MS } from './hibernation';

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

/** A window that was just put into the tray. */
function hiddenWindow() {
  const window = { waiting: true, free: true, released: false };
  const questions: number[] = [];
  const hibernation = new Hibernation({
    waiting: () => window.waiting,
    free: () => window.free,
    ask: (id) => void questions.push(id),
    release: () => {
      Object.assign(window, { waiting: false, released: true });
      hibernation.update();
    },
  });
  const setWaiting = (waiting: boolean) => {
    window.waiting = waiting;
    hibernation.update();
  };
  const answer = (idle: boolean) => {
    const question = questions.at(-1);
    if (question === undefined) throw new Error('The page was not asked.');
    hibernation.answer(question, idle);
  };
  hibernation.update();
  return { window, questions, hibernation, setWaiting, answer };
}

it('releases a page that agrees after the whole wait', () => {
  const { window, questions, answer } = hiddenWindow();
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS - 1);
  expect(questions).toEqual([]);
  vi.advanceTimersByTime(1);
  expect(window.released).toBe(false);
  answer(true);
  expect(window.released).toBe(true);
  expect(vi.getTimerCount()).toBe(0);
});

it('starts the wait over when the window was opened in between', () => {
  const { questions, setWaiting } = hiddenWindow();
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS - 1);
  setWaiting(false);
  setWaiting(true);
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS - 1);
  expect(questions).toEqual([]);
  vi.advanceTimersByTime(1);
  expect(questions).toHaveLength(1);
});

it('ignores an answer from before the window was opened and hidden again', () => {
  const { window, questions, hibernation, setWaiting } = hiddenWindow();
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS);
  const [early] = questions;
  setWaiting(false);
  hibernation.answer(early!, true);
  setWaiting(true);
  hibernation.answer(early!, true);
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS);
  // The page now has something to lose, which the early answer did not know.
  hibernation.answer(early!, true);
  expect(window.released).toBe(false);
});

it('asks again until the page has nothing to lose', () => {
  const { window, questions, answer } = hiddenWindow();
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS);
  answer(false);
  // No answer at all, as from a page that has crashed.
  vi.advanceTimersByTime(RETRY_MS);
  expect(questions).toHaveLength(2);
  vi.advanceTimersByTime(RETRY_MS);
  answer(true);
  expect(window.released).toBe(true);
});

it('waits for what the page does not know about, also while it answers', () => {
  const { window, questions, answer } = hiddenWindow();
  window.free = false;
  vi.advanceTimersByTime(HIBERNATE_AFTER_MS);
  expect(questions).toEqual([]);

  window.free = true;
  vi.advanceTimersByTime(RETRY_MS);
  window.free = false;
  answer(true);
  expect(window.released).toBe(false);

  window.free = true;
  vi.advanceTimersByTime(RETRY_MS);
  answer(true);
  expect(window.released).toBe(true);
});
