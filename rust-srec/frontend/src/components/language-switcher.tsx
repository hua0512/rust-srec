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
import { msg } from '@lingui/core/macro';
import { toast } from 'sonner';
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
    try {
      await updateLocale({ data: locale });
      await dynamicActivate(i18n, locale);
    } catch (error) {
      console.error('Failed to switch the language:', error);
      toast.error(
        i18n._(
          msg`Could not switch the language. Reload the page and try again.`,
        ),
      );
      return;
    }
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
          <DropdownMenuItem
            key={locale}
            onClick={() => void changeLocale(locale)}
          >
            {localeNativeNames[locale]}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
