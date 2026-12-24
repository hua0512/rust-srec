import { CardContent } from '@/components/ui/card';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import type { ReactNode } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { useQuery } from '@tanstack/react-query';
import { Cookie, Tv, Edit } from 'lucide-react';
import { engineLabel, enginesQueryOptions } from '@/api/engines';
import { queryKeys } from '@/api/query-keys';
import { PlatformConfigSchema } from '@/api/schemas';
import { getGlobalConfig } from '@/server/functions/config';
import { z } from 'zod';
import { cn } from '@/lib/utils';
import {
  getPlatformColor,
  getPlatformIcon,
} from '@/components/pipeline/constants';
import { formatPlatformName } from '@/lib/platform';
import {
  CardHeaderRow,
  CardIconTile,
  CardMenuButton,
  DecoratedCard,
} from '@/components/shared/decorated-card';

interface PlatformCardProps {
  platform: z.infer<typeof PlatformConfigSchema>;
  onEdit: () => void;
}

function formatSeconds(ms: number) {
  return `${Number((ms / 1000).toFixed(1))}s`;
}

/** One "label: value" line; the value truncates and keeps its full text as a tooltip. */
function DetailRow({ label, value }: { label: ReactNode; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-3">
      <dt className="shrink-0 text-muted-foreground">{label}</dt>
      <dd className="truncate font-medium text-foreground/90" title={value}>
        {value}
      </dd>
    </div>
  );
}

export function PlatformCard({ platform, onEdit }: PlatformCardProps) {
  const Icon = getPlatformIcon(platform.name);
  const colorClass = getPlatformColor(platform.name);
  const { i18n } = useLingui();
  const { data: engines } = useQuery(enginesQueryOptions);
  const { data: globalConfig } = useQuery({
    queryKey: queryKeys.config.global(),
    queryFn: () => getGlobalConfig(),
  });

  // A platform without its own delay uses the global one.
  const delayLabel = (own?: number | null, inherited?: number) => {
    if (own != null) return formatSeconds(own);
    if (inherited === undefined) return i18n._(msg`Default`);
    const fallback = formatSeconds(inherited);
    return i18n._(msg`Default (${fallback})`);
  };

  return (
    <DecoratedCard className="gap-3 py-4">
      <CardHeaderRow
        className="px-4"
        icon={
          <CardIconTile
            icon={Icon}
            className={cn(
              'rounded-xl group-hover:scale-105 group-hover:rotate-0',
              colorClass,
            )}
          />
        }
        title={formatPlatformName(platform.name)}
        titleClassName="font-semibold"
        subtitle={
          <>
            {platform.record_danmu && (
              <div className="flex items-center gap-1 text-green-700 dark:text-green-400 bg-green-500/10 px-1.5 py-0.5 rounded-full border border-green-500/10">
                <Tv className="w-3 h-3" />
                <span>
                  <Trans>Danmu</Trans>
                </span>
              </div>
            )}
            {/* Only a selection that names accounts; inherit/none sign in anonymously. */}
            {(platform.credential_selection?.mode === 'fixed' ||
              platform.credential_selection?.mode === 'pool') && (
              <div className="flex items-center gap-1 text-orange-700 dark:text-orange-400 bg-orange-500/10 px-1.5 py-0.5 rounded-full border border-orange-500/10">
                <Cookie className="w-3 h-3" />
                <span>
                  <Trans context="platform badge">Accounts</Trans>
                </span>
              </div>
            )}
          </>
        }
        actions={
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <CardMenuButton />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-48">
              <DropdownMenuItem onClick={onEdit}>
                <Edit className="mr-2 h-4 w-4" /> <Trans>Edit</Trans>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        }
      />

      <CardContent className="relative flex-1 z-10 px-4">
        <dl className="space-y-2 text-xs">
          <DetailRow
            label={<Trans>Streamer Check</Trans>}
            value={delayLabel(
              platform.streamer_check_delay_ms,
              globalConfig?.streamer_check_delay_ms,
            )}
          />
          <DetailRow
            label={<Trans>Offline Check</Trans>}
            value={delayLabel(
              platform.offline_check_delay_ms,
              globalConfig?.offline_check_delay_ms,
            )}
          />
          {platform.output_folder && (
            <DetailRow
              label={<Trans>Output</Trans>}
              value={platform.output_folder}
            />
          )}
          {platform.download_engine && (
            <DetailRow
              label={<Trans>Engine</Trans>}
              value={engineLabel(platform.download_engine, engines)}
            />
          )}
        </dl>
      </CardContent>
    </DecoratedCard>
  );
}
