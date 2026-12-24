import { serialize } from 'cookie-es';
import { localeStorageKey, type Locale } from './i18n';

const LOCALE_COOKIE_MAX_AGE = 60 * 60 * 24 * 365; // 1 year

/** The `Set-Cookie` value that remembers the chosen language. */
export function localeCookie(locale: Locale): string {
  return serialize(localeStorageKey, locale, {
    maxAge: LOCALE_COOKIE_MAX_AGE,
    path: '/',
    sameSite: 'lax',
  });
}
