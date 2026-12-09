import { Languages } from 'lucide-react';
import { Button } from './ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from './ui/dropdown-menu';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  TooltipProvider,
} from '@/components/ui/tooltip';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import {
  dynamicActivate,
  Locale,
  localeNativeNames,
  locales,
} from '@/integrations/lingui/i18n';
import { updateLocale } from '@/server/functions/locale';
import { useRouter } from '@tanstack/react-router';

export function LanguageSwitcher() {
  const { i18n } = useLingui();
  const router = useRouter();

  const changeLocale = async (locale: Locale) => {
    // 1. Update the cookie and session on the server
    await updateLocale({ data: locale });
    // 2. Load and activate the new locale on the client
    await dynamicActivate(i18n, locale);
    // 3. Invalidate the router to refresh data if needed
    await router.invalidate();
  };

  return (
    <DropdownMenu>
      <TooltipProvider disableHoverableContent>
        <Tooltip delayDuration={100}>
          <TooltipTrigger asChild>
            <DropdownMenuTrigger asChild>
              <Button
                variant="outline"
                size="icon"
                className="rounded-(--icon-btn-radius,9999px) w-8 h-8"
              >
                <Languages className="h-[1.2rem] w-[1.2rem]" />
                <span className="sr-only">
                  <Trans>Switch language</Trans>
                </span>
              </Button>
            </DropdownMenuTrigger>
          </TooltipTrigger>
          <TooltipContent side="bottom">
            <Trans>Switch language</Trans>
          </TooltipContent>
        </Tooltip>
      </TooltipProvider>
      <DropdownMenuContent align="end">
        {locales.map((locale) => (
          <DropdownMenuItem key={locale} onClick={() => changeLocale(locale)}>
            {localeNativeNames[locale]}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
