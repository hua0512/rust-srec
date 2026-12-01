import { createContext, useContext } from 'react';
import { DEFAULT_LOCALE, NON_DEFAULT_LOCALES } from './locales';
import type { LocaleConfig, SiteDictionary } from './types';

export const LOCALE_STORAGE_KEY = 'rs-docs-locale';
export const LOCALE_SESSION_OVERRIDE_KEY = 'rs-docs-locale-override';

export function saveLocalePreference(locale: string): void {
  if (typeof window === 'undefined') return;
  try {
    window.sessionStorage.removeItem(LOCALE_SESSION_OVERRIDE_KEY);
  } catch {
    // ignore private browsing restrictions
  }
  try {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  } catch {
    // ignore private browsing restrictions
  }
}

const DICT_LOADERS: Record<string, () => Promise<SiteDictionary>> = {
  en: () => import('./en').then((m) => m.enDictionary),
  zh: () => import('./zh').then((m) => m.zhDictionary),
};

const loadedDicts = new Map<string, SiteDictionary>();

export async function loadDictionary(locale: string): Promise<SiteDictionary> {
  const cached = loadedDicts.get(locale);
  if (cached) return cached;
  const loader = DICT_LOADERS[locale] ?? DICT_LOADERS[DEFAULT_LOCALE];
  const dict = await loader();
  loadedDicts.set(locale, dict);
  return dict;
}

export function getLoadedDictionary(locale: string): SiteDictionary | null {
  return loadedDicts.get(locale) ?? loadedDicts.get(DEFAULT_LOCALE) ?? null;
}

export function stripBasePath(pathname: string): string {
  const base = import.meta.env.BASE_URL || '/';
  if (base !== '/' && pathname.startsWith(base)) {
    const rest = pathname.slice(base.length - 1);
    return rest.startsWith('/') ? rest : `/${rest}`;
  }
  return pathname.startsWith('/') ? pathname : `/${pathname}`;
}

export function detectLocaleFromPath(pathname: string): string {
  const clean = stripBasePath(pathname);
  for (const code of NON_DEFAULT_LOCALES) {
    if (clean === `/${code}` || clean.startsWith(`/${code}/`)) {
      return code;
    }
  }
  return DEFAULT_LOCALE;
}

export function stripLocale(pathname: string): string {
  const clean = stripBasePath(pathname);
  const hashIdx = clean.indexOf('#');
  const rawPath = hashIdx >= 0 ? clean.slice(0, hashIdx) : clean;
  const hash = hashIdx >= 0 ? clean.slice(hashIdx) : '';

  for (const code of [...NON_DEFAULT_LOCALES, DEFAULT_LOCALE]) {
    if (rawPath === `/${code}`) return `/${hash}`;
    if (rawPath.startsWith(`/${code}/`)) {
      const stripped = rawPath.slice(code.length + 1);
      return `${stripped || '/'}${hash}`;
    }
  }
  return `${rawPath || '/'}${hash}`;
}

export function localizePath(canonicalPath: string, locale: string): string {
  if (/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(canonicalPath)) {
    return canonicalPath;
  }
  if (canonicalPath.startsWith('#')) {
    return canonicalPath;
  }
  const clean = stripLocale(canonicalPath);
  const hashIdx = clean.indexOf('#');
  const rawPath = hashIdx >= 0 ? clean.slice(0, hashIdx) : clean;
  const hash = hashIdx >= 0 ? clean.slice(hashIdx) : '';
  const normalized = rawPath.startsWith('/') ? rawPath : `/${rawPath}`;

  if (locale === DEFAULT_LOCALE) {
    return `${normalized}${hash}`;
  }
  if (normalized === '/') {
    return `/${locale}/${hash}`;
  }
  return `/${locale}${normalized}${hash}`;
}

export interface I18nContextValue {
  locale: string;
  localeConfig: LocaleConfig;
  t: SiteDictionary;
  localize: (canonicalPath: string) => string;
}

export const I18nContext = createContext<I18nContextValue | null>(null);

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    throw new Error('useI18n must be used within I18nContext.Provider');
  }
  return ctx;
}
