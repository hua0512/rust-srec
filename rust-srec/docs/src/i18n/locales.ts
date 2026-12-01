import localesJson from '../../locales.json';
import type { LocaleConfig } from './types';

export const LOCALES: LocaleConfig[] = localesJson;

export const DEFAULT_LOCALE: string =
  LOCALES.find((item) => item.default)?.code ?? LOCALES[0].code;

export const NON_DEFAULT_LOCALES: string[] = LOCALES.filter(
  (item) => item.code !== DEFAULT_LOCALE,
).map((item) => item.code);

export function getLocaleConfig(code: string): LocaleConfig {
  return LOCALES.find((item) => item.code === code) ?? LOCALES[0];
}
