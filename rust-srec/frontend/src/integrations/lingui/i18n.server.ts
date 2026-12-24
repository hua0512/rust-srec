import { parse } from 'cookie-es';
import {
  defaultLocale,
  getPreferredLocale,
  isLocaleValid,
  localeStorageKey,
  type Locale,
} from './i18n';

/**
 * The language of a request and where it comes from: a `?locale=` in the
 * address, the remembered choice, or a guess from the browser's languages.
 */
export function getLocaleFromRequest(request: Request): {
  locale: Locale;
  source: 'address' | 'cookie' | 'browser';
} {
  const headers = request.headers;
  const url = new URL(request.url);
  const queryLocale = url.searchParams.get('locale') ?? '';

  if (isLocaleValid(queryLocale)) {
    return { locale: queryLocale, source: 'address' };
  }

  const cookie = parse(headers.get('cookie') ?? '');
  const savedLocale = cookie[localeStorageKey];
  if (savedLocale && isLocaleValid(savedLocale)) {
    return { locale: savedLocale, source: 'cookie' };
  }

  const acceptedLanguages = headers.get('accept-language')?.split(',') ?? [];
  for (const lang of acceptedLanguages) {
    const tag = lang.split(';')[0].trim();
    const preferred = getPreferredLocale(tag);
    if (preferred) {
      return { locale: preferred, source: 'browser' };
    }
  }

  return { locale: defaultLocale, source: 'browser' };
}
