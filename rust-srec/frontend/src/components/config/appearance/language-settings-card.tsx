import { useState } from 'react';
import { useRouter } from '@tanstack/react-router';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { Check, Languages, Loader2 } from 'lucide-react';
import { toast } from 'sonner';

import { SettingsCard } from '@/components/config/settings-card';
import { Badge } from '@/components/ui/badge';
import {
  dynamicActivate,
  type Locale,
  localeNativeNames,
} from '@/integrations/lingui/i18n';
import { cn } from '@/lib/utils';
import { updateLocale } from '@/server/functions/locale';

/** Display-language selector rendered on the Appearance & Language settings page. */
export function LanguageSettingsCard() {
  const { i18n } = useLingui();
  const router = useRouter();
  const [pendingLocale, setPendingLocale] = useState<Locale | null>(null);

  const locales: Array<{
    code: Locale;
    badge: string;
    name: string;
    nativeName: string;
    description: string;
  }> = [
    {
      code: 'en',
      badge: 'EN',
      name: 'English',
      nativeName: localeNativeNames.en,
      description: i18n._(msg`English (International)`),
    },
    {
      code: 'zh-CN',
      badge: '中',
      name: 'Chinese',
      nativeName: localeNativeNames['zh-CN'],
      description: i18n._(msg`Chinese Simplified`),
    },
  ];

  const changeLocale = async (locale: Locale) => {
    if (pendingLocale !== null || i18n.locale === locale) return;
    setPendingLocale(locale);
    try {
      await updateLocale({ data: locale });
      await dynamicActivate(i18n, locale);
      await router.invalidate();
    } catch (error) {
      toast.error(
        error instanceof Error
          ? error.message
          : i18n._(msg`Failed to change language`),
      );
    } finally {
      setPendingLocale(null);
    }
  };

  return (
    <SettingsCard
      title={<Trans>Language</Trans>}
      description={
        <Trans>Choose the display language for the web interface.</Trans>
      }
      icon={Languages}
    >
      <div className="grid grid-cols-1 @md:grid-cols-2 gap-3">
        {locales.map((locale) => {
          const isActive = i18n.locale === locale.code;
          const isSwitching = pendingLocale === locale.code;

          return (
            <button
              key={locale.code}
              type="button"
              aria-pressed={isActive}
              disabled={pendingLocale !== null}
              onClick={() => void changeLocale(locale.code)}
              className={cn(
                'group flex items-center justify-between gap-3.5 rounded-xl border-solid [border-width:var(--control-border-width,1px)] p-4 text-left transition-colors cursor-pointer outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-60',
                isActive
                  ? 'border-primary bg-primary/[0.08] [box-shadow:var(--control-shadow,none)]'
                  : 'border-border/70 bg-card/60 hover:bg-muted/40 hover:border-border',
              )}
            >
              <div className="flex items-center gap-3.5 min-w-0">
                <span
                  aria-hidden="true"
                  className={cn(
                    'flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border-solid [border-width:var(--control-border-width,1px)] text-sm font-bold tracking-tight transition-colors',
                    isActive
                      ? 'border-primary/35 bg-primary/15 text-primary'
                      : 'border-border/60 bg-muted/60 text-muted-foreground group-hover:text-foreground',
                  )}
                >
                  {locale.badge}
                </span>

                <div className="min-w-0 space-y-0.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-semibold tracking-tight text-foreground truncate">
                      {locale.nativeName}
                    </span>
                    {isActive && (
                      <Badge
                        variant="outline"
                        className="border-primary/35 bg-primary/10 text-primary text-[10px] h-4.5 px-1.5"
                      >
                        <Trans>Active</Trans>
                      </Badge>
                    )}
                  </div>
                  <p className="text-xs text-muted-foreground truncate">
                    {locale.name} — {locale.description}
                  </p>
                </div>
              </div>

              <span
                aria-hidden="true"
                className={cn(
                  'flex h-7 w-7 shrink-0 items-center justify-center rounded-full border transition-colors',
                  isActive
                    ? 'border-primary bg-primary text-primary-foreground'
                    : 'border-border/70 text-transparent group-hover:border-primary/40',
                )}
              >
                {isSwitching ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-primary" />
                ) : (
                  <Check className="h-3.5 w-3.5" />
                )}
              </span>
            </button>
          );
        })}
      </div>
    </SettingsCard>
  );
}
