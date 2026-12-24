import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { ExternalLink } from 'lucide-react';

import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';

/** Opens a streamer's channel on its platform, with the address in a tooltip. */
export function ChannelLink({
  url,
  className,
}: {
  url: string;
  className?: string;
}) {
  const { i18n } = useLingui();
  return (
    <TooltipProvider>
      <Tooltip>
        <TooltipTrigger asChild>
          <a
            href={url}
            target="_blank"
            rel="noopener noreferrer"
            aria-label={i18n._(msg`Open channel`)}
            className={cn(
              'rounded-full p-1 text-muted-foreground outline-none transition hover:bg-muted hover:text-primary focus-visible:ring-[3px] focus-visible:ring-ring/50',
              className,
            )}
          >
            <ExternalLink className="size-3" aria-hidden="true" />
          </a>
        </TooltipTrigger>
        <TooltipContent>
          <p className="max-w-[300px] break-all font-mono text-xs">{url}</p>
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}
