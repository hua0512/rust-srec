import './styles.css';

import React from 'react';
import { createRoot } from 'react-dom/client';
import { setupI18n, type I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { toast } from 'sonner';

import { desktopInitialState } from './desktop/bridge';
import { DesktopApp, FirstContent } from './desktop/desktop-app';
import { DesktopErrorBoundary } from './desktop/desktop-error-boundary';
import { syncDesktopLocale } from './desktop/desktop-settings';
import { createFrontendFailure, FatalScreen } from './desktop/fatal-screen';
import {
  createDesktopErrorController,
  FALLBACK_ERROR_MESSAGE,
} from './desktop/runtime-error-handler';
import { getRouter } from './router.desktop';
import {
  defaultLocale,
  dynamicActivate,
  getPreferredLocale,
  isLocaleValid,
  localeStorageKey,
  type Locale,
} from './integrations/lingui/i18n';

const rootEl = document.getElementById('root')!;
const root = createRoot(rootEl);

let activeI18n: I18n | null = null;

const errorController = createDesktopErrorController({
  onBootFatal: (error) => {
    root.render(
      <FirstContent>
        <FatalScreen failure={createFrontendFailure(error)} />
      </FirstContent>,
    );
  },
  onRuntimeError: (message, error) => {
    console.error('[desktop] unhandled runtime error:', error);
    const localized =
      message === FALLBACK_ERROR_MESSAGE && activeI18n
        ? activeI18n._(msg`An unexpected error occurred`)
        : message;
    toast.error(localized);
  },
});

window.addEventListener('error', (e) => {
  errorController.handleError(e);
});

window.addEventListener('unhandledrejection', (e) => {
  errorController.handleError((e as PromiseRejectionEvent).reason);
});

interface ResolvedInitialLocale {
  locale: Locale;
  /** True when loaded from the user's explicit `localStorage` preference. */
  explicit: boolean;
}

function resolveInitialLocale(): ResolvedInitialLocale {
  try {
    const stored = window.localStorage.getItem(localeStorageKey);
    if (stored && isLocaleValid(stored)) {
      return { locale: stored, explicit: true };
    }
  } catch {
    // ignore localStorage errors
  }

  const saved = desktopInitialState()?.locale;
  if (saved && isLocaleValid(saved)) {
    return { locale: saved, explicit: false };
  }

  const preferred = getPreferredLocale(navigator.language);
  return { locale: preferred ?? defaultLocale, explicit: false };
}

async function bootstrap() {
  const i18n = setupI18n();
  activeI18n = i18n;
  const { locale, explicit } = resolveInitialLocale();
  void syncDesktopLocale(locale, { persist: explicit });

  // Without its catalog the first render would show message ids. If it cannot
  // be loaded, an empty one still lets I18nProvider render.
  try {
    await dynamicActivate(i18n, locale);
  } catch (error) {
    console.error(
      `[desktop] failed to load locale catalog "${locale}", falling back to empty catalog:`,
      error,
    );
    i18n.load(locale, {});
    i18n.activate(locale);
  }

  const router = getRouter(i18n);

  function MarkMounted() {
    React.useEffect(() => errorController.markMounted(), []);
    return null;
  }

  root.render(
    <React.StrictMode>
      <DesktopErrorBoundary>
        <DesktopApp i18n={i18n} router={router} />
      </DesktopErrorBoundary>
      <MarkMounted />
    </React.StrictMode>,
  );
}

bootstrap().catch((e) => {
  errorController.handleError(e);
});
