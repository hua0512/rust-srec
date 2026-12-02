import { createServerFn } from '@/server/createServerFn';
import { parseInput } from '../validate';
import { serialize } from 'cookie-es';
import {
  isLocaleValid,
  Locale,
  localeStorageKey,
} from '../../integrations/lingui/i18n';
import { isDesktopBuild } from '@/utils/desktop';
import { syncDesktopLocale } from '@/desktop/desktop-settings';
import { z } from 'zod';

export const updateLocale = createServerFn({ method: 'POST' })
  .validator((locale: string) => parseInput(z.string(), locale) as Locale)
  .handler(async ({ data }) => {
    if (isLocaleValid(data)) {
      if (isDesktopBuild()) {
        if (typeof window !== 'undefined') {
          window.localStorage.setItem(localeStorageKey, data);
        }
        await syncDesktopLocale(data, { persist: true });
        return;
      }

      const { setResponseHeader } =
        await import('@tanstack/react-start/server');
      setResponseHeader(
        'Set-Cookie',
        serialize(localeStorageKey, data, {
          maxAge: 30 * 24 * 60 * 60,
          path: '/',
          sameSite: 'lax',
        }),
      );
    }
  });
