import { useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Loader2, RotateCcw } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  GLOBAL_ROUTE_INHERIT,
  ProxyRoutePicker,
  isFfmpegEngine,
} from '@/components/config/shared/proxy-route-picker';
import { HeadersEditor } from '@/components/downloads/headers-editor';
import {
  MAX_CUSTOM_HEADERS,
  buildCustomHeaders,
  findIncompleteHeaderRowIndex,
  type CustomHeaderRow,
  type QuickHeaderValues,
} from '@/lib/direct-download-headers';
import { errorMessage } from '@/lib/api-error';
import { retryDirectDownload } from '@/server/functions/direct-downloads';
import { enginesQueryOptions } from '@/api/engines';
import { invalidateDirectDownloadQueries } from '@/api/direct-downloads';
import {
  INHERIT_ROUTE,
  type DirectDownload,
  type DirectStreamFormat,
  type ProxyRoute,
} from '@/api/schemas';

const DEFAULT_SENTINEL = '__default__';
type HeaderRetryAction = 'keep' | 'replace' | 'clear';

function sameProxyRoute(a: ProxyRoute, b: ProxyRoute): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === 'proxy' && b.kind === 'proxy') return a.id === b.id;
  return true;
}

export interface RetryDownloadDialogProps {
  download: DirectDownload | null;
  onOpenChange: (open: boolean) => void;
}

export function RetryDownloadDialog({
  download,
  onOpenChange,
}: RetryDownloadDialogProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const [url, setUrl] = useState('');
  const [format, setFormat] = useState<DirectStreamFormat>('auto');
  const [engineId, setEngineId] = useState<string>(DEFAULT_SENTINEL);
  const [proxyRoute, setProxyRoute] = useState<ProxyRoute>(INHERIT_ROUTE);
  const [headerAction, setHeaderAction] = useState<HeaderRetryAction>('keep');
  const [quickHeaders, setQuickHeaders] = useState<QuickHeaderValues>({});
  const [headerRows, setHeaderRows] = useState<CustomHeaderRow[]>([]);

  useEffect(() => {
    if (!download) return;
    setUrl(download.url);
    setFormat(download.requested_format);
    setEngineId(download.engine_id ?? DEFAULT_SENTINEL);
    setProxyRoute(download.proxy_route);
    setHeaderAction(download.has_custom_headers ? 'keep' : 'replace');
    setQuickHeaders({});
    setHeaderRows([]);
  }, [download]);

  const { data: engines } = useQuery({
    ...enginesQueryOptions,
    enabled: Boolean(download),
  });

  const supportedEngines = useMemo(
    () =>
      (engines ?? []).filter(
        (engine) =>
          engine.engine_type === 'MESIO' || engine.engine_type === 'FFMPEG',
      ),
    [engines],
  );
  const usingFfmpeg = isFfmpegEngine(
    engineId !== DEFAULT_SENTINEL ? engineId : undefined,
    engines,
  );

  const retryMutation = useMutation({
    mutationFn: () => {
      if (!download) throw new Error('No download selected');
      let headers: Record<string, string> | undefined;
      if (download.has_custom_headers) {
        if (headerAction === 'clear') {
          headers = {};
        } else if (headerAction === 'replace') {
          headers = buildCustomHeaders(quickHeaders, headerRows) ?? {};
        }
      } else {
        headers = buildCustomHeaders(quickHeaders, headerRows);
      }
      return retryDirectDownload({
        data: {
          id: download.id,
          body: {
            url: url.trim() !== download.url ? url.trim() : undefined,
            format: format !== download.requested_format ? format : undefined,
            headers,
            proxy_route: !sameProxyRoute(proxyRoute, download.proxy_route)
              ? proxyRoute
              : undefined,
            engine_id:
              engineId === DEFAULT_SENTINEL
                ? download.engine_id
                  ? null
                  : undefined
                : engineId !== download.engine_id
                  ? engineId
                  : undefined,
          },
        },
      });
    },
    onSuccess: () => {
      void invalidateDirectDownloadQueries(queryClient);
      toast.success(i18n._(msg`Download restarted`));
      onOpenChange(false);
    },
    onError: (err) => {
      toast.error(errorMessage(err, i18n._(msg`Failed to retry download`)));
    },
  });

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!url.trim()) {
      toast.error(i18n._(msg`Please enter a stream URL`));
      return;
    }
    const editingHeaders =
      !download?.has_custom_headers || headerAction === 'replace';
    if (editingHeaders) {
      if (findIncompleteHeaderRowIndex(headerRows) !== -1) {
        toast.error(
          i18n._(
            msg`Enter both a header name and value, or remove the incomplete row`,
          ),
        );
        return;
      }
      const built = buildCustomHeaders(quickHeaders, headerRows);
      if (built && Object.keys(built).length > MAX_CUSTOM_HEADERS) {
        toast.error(
          i18n._(msg`At most ${MAX_CUSTOM_HEADERS} custom headers are allowed`),
        );
        return;
      }
      if (
        download?.has_custom_headers &&
        headerAction === 'replace' &&
        !built
      ) {
        toast.error(
          i18n._(
            msg`Enter at least one replacement header, or choose Clear saved headers`,
          ),
        );
        return;
      }
    }
    retryMutation.mutate();
  };

  return (
    <Dialog open={Boolean(download)} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg max-h-[90vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <RotateCcw className="h-4 w-4 text-primary" />
            <Trans>Retry Download</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              Restart the download or replace an expired stream URL and custom
              headers.
            </Trans>
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="space-y-4">
          <div className="space-y-1.5">
            <Label htmlFor="retry-url">
              <Trans context="direct-download">Stream URL</Trans>
            </Label>
            <Input
              id="retry-url"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              disabled={retryMutation.isPending}
              className="font-mono text-xs"
            />
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor="retry-format">
                <Trans>Stream Format</Trans>
              </Label>
              <Select
                value={format}
                onValueChange={(v) => setFormat(v as DirectStreamFormat)}
                disabled={retryMutation.isPending}
              >
                <SelectTrigger id="retry-format">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="auto">
                    <Trans>Auto-detect</Trans>
                  </SelectItem>
                  <SelectItem value="flv">FLV</SelectItem>
                  <SelectItem value="hls">HLS (M3U8)</SelectItem>
                </SelectContent>
              </Select>
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="retry-engine">
                <Trans>Download Engine</Trans>
              </Label>
              <Select
                value={engineId}
                onValueChange={setEngineId}
                disabled={retryMutation.isPending}
              >
                <SelectTrigger id="retry-engine">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={DEFAULT_SENTINEL}>
                    <Trans>Default (Mesio)</Trans>
                  </SelectItem>
                  {supportedEngines.map((engine) => (
                    <SelectItem key={engine.id} value={engine.id}>
                      {engine.name} ({engine.engine_type})
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>

          <div className="space-y-1.5">
            <Label className="text-xs">
              <Trans>Proxy</Trans>
            </Label>
            <ProxyRoutePicker
              value={proxyRoute}
              onChange={setProxyRoute}
              inherit={GLOBAL_ROUTE_INHERIT}
              ffmpeg={usingFfmpeg}
            />
          </div>

          <div className="space-y-3 rounded-lg border border-border/60 p-3">
            {download?.has_custom_headers ? (
              <>
                <div className="space-y-1.5">
                  <Label
                    htmlFor="retry-headers-mode"
                    className="text-xs font-medium"
                  >
                    <Trans>Custom Headers</Trans>
                  </Label>
                  <Select
                    value={headerAction}
                    onValueChange={(v) =>
                      setHeaderAction(v as HeaderRetryAction)
                    }
                    disabled={retryMutation.isPending}
                  >
                    <SelectTrigger
                      id="retry-headers-mode"
                      className="h-9 text-xs"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="keep">
                        <Trans>Keep saved headers</Trans>
                      </SelectItem>
                      <SelectItem value="replace">
                        <Trans>Replace all saved headers</Trans>
                      </SelectItem>
                      <SelectItem value="clear">
                        <Trans>Clear saved headers</Trans>
                      </SelectItem>
                    </SelectContent>
                  </Select>
                  <p className="text-xs text-muted-foreground">
                    {headerAction === 'keep' ? (
                      <Trans>
                        Saved headers ({download.header_names.join(', ')}) will
                        be reused.
                      </Trans>
                    ) : headerAction === 'replace' ? (
                      <Trans>
                        Replaces all previously saved headers (
                        {download.header_names.join(', ')}). Re-enter every
                        header the stream requires.
                      </Trans>
                    ) : (
                      <Trans>
                        Removes all saved custom headers before retrying.
                      </Trans>
                    )}
                  </p>
                </div>
                {headerAction === 'replace' && (
                  <HeadersEditor
                    quick={quickHeaders}
                    onQuickChange={setQuickHeaders}
                    rows={headerRows}
                    onRowsChange={setHeaderRows}
                    disabled={retryMutation.isPending}
                  />
                )}
              </>
            ) : (
              <>
                <div className="space-y-0.5">
                  <Label className="text-xs font-medium">
                    <Trans>Custom Headers (Optional)</Trans>
                  </Label>
                  <p className="text-xs text-muted-foreground">
                    <Trans>
                      Leave empty to retry without custom HTTP headers.
                    </Trans>
                  </p>
                </div>
                <HeadersEditor
                  quick={quickHeaders}
                  onQuickChange={setQuickHeaders}
                  rows={headerRows}
                  onRowsChange={setHeaderRows}
                  disabled={retryMutation.isPending}
                />
              </>
            )}
          </div>

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
              disabled={retryMutation.isPending}
            >
              <Trans>Cancel</Trans>
            </Button>
            <Button
              type="submit"
              disabled={retryMutation.isPending}
              className="gap-2"
            >
              {retryMutation.isPending ? (
                <Loader2 className="h-4 w-4 animate-spin" />
              ) : (
                <RotateCcw className="h-4 w-4" />
              )}
              <Trans>Retry</Trans>
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
