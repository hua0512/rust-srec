import { useLingui } from '@lingui/react';

import { useNow } from '@/hooks/use-now';
import { formatRelativeTime } from '@/lib/datetime';

/** `date` relative to now ("5 minutes ago"), kept current while it is shown. */
export function RelativeTime({ date }: { date: string | Date }) {
  const { i18n } = useLingui();
  useNow();
  return formatRelativeTime(date, i18n.locale);
}
