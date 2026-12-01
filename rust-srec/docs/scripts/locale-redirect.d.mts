export interface LocaleRedirectEntry {
  code: string;
  langAttr?: string;
  default?: boolean;
}

export declare const LOCALE_STORAGE_KEY: string;
export declare const LOCALE_SESSION_OVERRIDE_KEY: string;
export declare const LOCALE_REDIRECT_SCRIPT_ID: string;

export declare function buildRootLocaleRedirectScript(
  localesConfig: LocaleRedirectEntry[],
  basePath?: string,
): string;

export declare function buildRootLocaleRedirectTag(
  localesConfig: LocaleRedirectEntry[],
  basePath?: string,
): string;

export declare function buildLegacyDefaultLocaleOverrideScript(
  defaultLocale: string,
): string;
