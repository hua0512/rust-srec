export type DocsTheme = 'light' | 'dark';

export const THEME_STORAGE_KEY = 'rs-docs-theme';
export const THEME_CHANGE_EVENT = 'rs-theme-change';

export function getCurrentTheme(): DocsTheme {
  if (typeof document === 'undefined') return 'light';
  return document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light';
}

export function applyTheme(theme: DocsTheme, persist = true): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  root.dataset.theme = theme;
  root.classList.toggle('dark', theme === 'dark');
  root.style.colorScheme = theme;
  if (persist) {
    try {
      localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      // ignore private browsing restrictions
    }
  }
  window.dispatchEvent(new CustomEvent<DocsTheme>(THEME_CHANGE_EVENT, { detail: theme }));
}

export function toggleThemeWithReveal(triggerEl?: HTMLElement | null): void {
  if (typeof document === 'undefined') return;
  const next: DocsTheme = getCurrentTheme() === 'dark' ? 'light' : 'dark';

  const reducedMotion =
    typeof window !== 'undefined' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  const doc = document as Document & {
    startViewTransition?: (cb: () => void) => { finished: Promise<void> };
  };

  if (reducedMotion || typeof doc.startViewTransition !== 'function') {
    applyTheme(next);
    return;
  }

  let x = window.innerWidth - 36;
  let y = 28;
  if (triggerEl) {
    const rect = triggerEl.getBoundingClientRect();
    x = Math.round(rect.left + rect.width / 2);
    y = Math.round(rect.top + rect.height / 2);
  }
  const maxX = Math.max(x, window.innerWidth - x);
  const maxY = Math.max(y, window.innerHeight - y);
  const radius = Math.ceil(Math.hypot(maxX, maxY));

  const root = document.documentElement;
  root.style.setProperty('--reveal-x', `${x}px`);
  root.style.setProperty('--reveal-y', `${y}px`);
  root.style.setProperty('--reveal-r', `${radius}px`);

  doc.startViewTransition(() => {
    applyTheme(next);
  });
}
