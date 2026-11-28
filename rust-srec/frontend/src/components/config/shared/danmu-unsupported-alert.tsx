import { Trans } from '@lingui/react/macro';
import { TriangleAlert } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';

/**
 * Warns that the platform being configured has no danmu support, so recording danmu collects
 * nothing and the paired segment pipeline, which waits for danmu, never runs. It informs only and
 * does not block saving.
 */
export function DanmuUnsupportedAlert() {
  return (
    <Alert className="bg-amber-500/5 border-amber-500/20 text-amber-600 dark:text-amber-400">
      <TriangleAlert className="h-4 w-4" />
      <AlertTitle>
        <Trans>Danmu is not available on this platform</Trans>
      </AlertTitle>
      <AlertDescription className="text-xs">
        <Trans>
          "Record Danmu" collects nothing here, and the "Paired Segment
          Pipeline" never runs because it needs danmu.
        </Trans>
      </AlertDescription>
    </Alert>
  );
}
