import { useEffect, useState } from 'react';
import { Link, rootRouteId, useMatch, useRouter } from '@tanstack/react-router';
import type { ErrorComponentProps } from '@tanstack/react-router';
import { Button } from '@/components/ui/button';
import { AlertCircle, ChevronDown, ChevronUp, RefreshCcw } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import {
  isChunkLoadError,
  reloadForMissingChunk,
} from '@/lib/chunk-load-error';
import { reloadPage } from '@/utils/reload-page';

function extractErrorMessage(error: unknown): string | null {
  if (error instanceof Error && error.message.trim()) {
    return error.message;
  }
  if (typeof error === 'string' && error.trim()) {
    return error;
  }
  return null;
}

export function DefaultCatchBoundary({ error }: ErrorComponentProps) {
  const router = useRouter();
  const isRoot = useMatch({
    strict: false,
    select: (state) => state.id === rootRouteId,
  });
  const [showDetails, setShowDetails] = useState(() => import.meta.env.DEV);
  const errorMessage = extractErrorMessage(error);
  const isMissingChunk = isChunkLoadError(error);

  useEffect(() => {
    console.error(error);
    // This boundary has replaced the page, so no form is left to lose. One in
    // a layout around it keeps the browser's own question before a reload.
    if (!isMissingChunk) return;
    const gone = new AbortController();
    void reloadForMissingChunk(gone.signal);
    return () => gone.abort();
  }, [error, isMissingChunk]);

  return (
    <div className="flex flex-col items-center justify-center min-h-[50vh] space-y-4 p-4 text-center">
      <AlertCircle className="h-24 w-24 text-destructive opacity-80" />
      <div className="space-y-2 max-w-md w-full">
        <h2 className="text-3xl font-bold tracking-tight">
          <Trans>Something went wrong!</Trans>
        </h2>
        {isMissingChunk && (
          <p className="text-sm text-muted-foreground">
            <Trans>
              This page could not be loaded. The app was probably updated since
              this tab was opened, so reload it to get the new version.
            </Trans>
          </p>
        )}
        {errorMessage && (
          <div className="space-y-2 pt-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-7 gap-1.5 text-xs text-muted-foreground"
              onClick={() => setShowDetails((prev) => !prev)}
            >
              {showDetails ? (
                <>
                  <ChevronUp className="h-3.5 w-3.5" aria-hidden="true" />
                  <Trans>Hide details</Trans>
                </>
              ) : (
                <>
                  <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
                  <Trans>Show details</Trans>
                </>
              )}
            </Button>
            {showDetails && (
              <pre className="rounded-lg border border-destructive/30 bg-destructive/5 p-3 text-left text-xs text-destructive whitespace-pre-wrap break-words overflow-auto max-h-48">
                <code>{errorMessage}</code>
              </pre>
            )}
          </div>
        )}
      </div>

      <div className="flex items-center gap-2">
        <Button
          onClick={() => {
            // Browsers remember a failed import, so asking the router again
            // would fail the same way.
            if (isMissingChunk) reloadPage();
            else void router.invalidate();
          }}
          variant="default"
        >
          <RefreshCcw className="mr-2 h-4 w-4" />
          {isMissingChunk ? (
            <Trans>Reload page</Trans>
          ) : (
            <Trans>Try Again</Trans>
          )}
        </Button>
        {isRoot ? (
          <Button variant="outline" asChild>
            <Link to="/">
              <Trans>Home</Trans>
            </Link>
          </Button>
        ) : (
          <Button
            variant="outline"
            onClick={(e) => {
              e.preventDefault();
              window.history.back();
            }}
          >
            <Trans>Go Back</Trans>
          </Button>
        )}
      </div>
    </div>
  );
}
