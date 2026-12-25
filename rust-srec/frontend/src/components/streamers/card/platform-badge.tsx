import { getPlatformIcon } from '@/components/pipeline/constants';
import type { Streamer } from '@/api/schemas/streamer';
import { formatPlatformName, streamerPlatform } from '@/lib/platform';
import { cn } from '@/lib/utils';

/** The platform a channel is on. */
export function PlatformBadge({
  streamer,
  className,
}: {
  streamer: Pick<Streamer, 'url' | 'platform_config_id'>;
  className?: string;
}) {
  const platform = streamerPlatform(streamer);
  const PlatformIcon = getPlatformIcon(platform);
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded-md border border-border/40 bg-muted/40 px-1.5 py-0.5 text-xs font-medium text-muted-foreground transition-colors group-hover:border-border/60',
        className,
      )}
    >
      <PlatformIcon className="size-3" />
      {formatPlatformName(platform)}
    </span>
  );
}
