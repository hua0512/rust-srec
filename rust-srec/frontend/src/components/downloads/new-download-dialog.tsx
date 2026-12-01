import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ChevronDown,
  Download,
  Loader2,
  Radio,
  Search,
  Settings2,
  Shield,
  Sparkles,
  Video,
} from 'lucide-react';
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
import { Textarea } from '@/components/ui/textarea';
import { Badge } from '@/components/ui/badge';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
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
  parseBatchUrlLines,
  type CustomHeaderRow,
  type QuickHeaderValues,
} from '@/lib/direct-download-headers';
import { formatBytes } from '@/lib/format';
import { errorMessage } from '@/lib/api-error';
import { cn } from '@/lib/utils';
import {
  createDirectDownload,
  createDirectDownloadsBatch,
  probeDirectDownload,
} from '@/server/functions/direct-downloads';
import { listPipelinePresets } from '@/server/functions/pipeline';
import { enginesQueryOptions } from '@/api/engines';
import { invalidateDirectDownloadQueries } from '@/api/direct-downloads';
import { queryKeys } from '@/api/query-keys';
import {
  INHERIT_ROUTE,
  type DirectStreamFormat,
  type ProbeDirectDownloadResponse,
  type ProxyRoute,
} from '@/api/schemas';

const DEFAULT_SENTINEL = '__default__';
const NONE_SENTINEL = '__none__';

export interface NewDownloadDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function NewDownloadDialog({
  open,
  onOpenChange,
}: NewDownloadDialogProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const [mode, setMode] = useState<'single' | 'batch'>('single');
  const [url, setUrl] = useState('');
  const [batchUrls, setBatchUrls] = useState('');
  const [name, setName] = useState('');
  const [format, setFormat] = useState<DirectStreamFormat>('auto');
  const [quickHeaders, setQuickHeaders] = useState<QuickHeaderValues>({});
  const [headerRows, setHeaderRows] = useState<CustomHeaderRow[]>([]);
  const [proxyRoute, setProxyRoute] = useState<ProxyRoute>(INHERIT_ROUTE);
  const [engineId, setEngineId] = useState<string>(DEFAULT_SENTINEL);
  const [outputDir, setOutputDir] = useState('');
  const [outputFilename, setOutputFilename] = useState('');
  const [outputFormat, setOutputFormat] = useState<string>(DEFAULT_SENTINEL);
  const [maxSegmentDurationSecs, setMaxSegmentDurationSecs] = useState('');
  const [maxSegmentSizeMb, setMaxSegmentSizeMb] = useState('');
  const [pipelinePresetId, setPipelinePresetId] =
    useState<string>(NONE_SENTINEL);
  const [networkOpen, setNetworkOpen] = useState(false);
  const [outputOpen, setOutputOpen] = useState(false);
  const [probeResult, setProbeResult] =
    useState<ProbeDirectDownloadResponse | null>(null);

  const { data: engines } = useQuery({
    ...enginesQueryOptions,
    enabled: open,
  });

  const { data: workflowsData } = useQuery({
    queryKey: queryKeys.pipeline.workflows.list({ limit: 100 }),
    queryFn: () => listPipelinePresets({ data: { limit: 100 } }),
    enabled: open,
  });

  // Direct downloads support Mesio and FFmpeg engines only (not Streamlink).
  const supportedEngines = useMemo(
    () =>
      (engines ?? []).filter(
        (engine) =>
          engine.engine_type === 'MESIO' || engine.engine_type === 'FFMPEG',
      ),
    [engines],
  );

  const workflows = workflowsData?.presets ?? [];

  const resetForm = () => {
    setUrl('');
    setBatchUrls('');
    setName('');
    setFormat('auto');
    setQuickHeaders({});
    setHeaderRows([]);
    setProxyRoute(INHERIT_ROUTE);
    setEngineId(DEFAULT_SENTINEL);
    setOutputDir('');
    setOutputFilename('');
    setOutputFormat(DEFAULT_SENTINEL);
    setMaxSegmentDurationSecs('');
    setMaxSegmentSizeMb('');
    setPipelinePresetId(NONE_SENTINEL);
    setProbeResult(null);
  };

  const probeMutation = useMutation({
    mutationFn: () => {
      const headers = buildCustomHeaders(quickHeaders, headerRows);
      return probeDirectDownload({
        data: {
          url: url.trim(),
          format,
          headers,
          proxy_route: proxyRoute,
        },
      });
    },
    onSuccess: (data) => {
      setProbeResult(data);
      if (!name.trim() && data.suggested_name) {
        setName(data.suggested_name);
      }
      toast.success(i18n._(msg`Detected ${data.format.toUpperCase()} stream`));
    },
    onError: (err) => {
      setProbeResult(null);
      toast.error(errorMessage(err, i18n._(msg`Failed to probe stream URL`)));
    },
  });

  const usingFfmpeg = isFfmpegEngine(
    engineId !== DEFAULT_SENTINEL ? engineId : undefined,
    engines,
  );

  const handleEngineChange = (nextEngineId: string) => {
    setEngineId(nextEngineId);
    if (
      !isFfmpegEngine(
        nextEngineId !== DEFAULT_SENTINEL ? nextEngineId : undefined,
        engines,
      )
    ) {
      setOutputFormat(DEFAULT_SENTINEL);
    }
  };

  const validateHeadersBeforeRequest = (): boolean => {
    if (findIncompleteHeaderRowIndex(headerRows) !== -1) {
      toast.error(
        i18n._(
          msg`Enter both a header name and value, or remove the incomplete row`,
        ),
      );
      setNetworkOpen(true);
      return false;
    }
    const headers = buildCustomHeaders(quickHeaders, headerRows);
    if (headers && Object.keys(headers).length > MAX_CUSTOM_HEADERS) {
      toast.error(
        i18n._(msg`At most ${MAX_CUSTOM_HEADERS} custom headers are allowed`),
      );
      setNetworkOpen(true);
      return false;
    }
    return true;
  };

  const buildSharedOptions = () => {
    const headers = buildCustomHeaders(quickHeaders, headerRows);
    const parsedDur = Number.parseInt(maxSegmentDurationSecs.trim(), 10);
    const parsedSizeMb = Number.parseFloat(maxSegmentSizeMb.trim());
    return {
      format,
      headers,
      proxy_route: proxyRoute,
      engine_id: engineId !== DEFAULT_SENTINEL ? engineId : undefined,
      output_dir: outputDir.trim() || undefined,
      output_filename: outputFilename.trim() || undefined,
      output_format:
        usingFfmpeg && outputFormat !== DEFAULT_SENTINEL
          ? outputFormat
          : undefined,
      max_segment_duration_secs:
        Number.isFinite(parsedDur) && parsedDur > 0 ? parsedDur : undefined,
      max_segment_size_bytes:
        Number.isFinite(parsedSizeMb) && parsedSizeMb > 0
          ? Math.round(parsedSizeMb * 1024 * 1024)
          : undefined,
      pipeline_preset_id:
        pipelinePresetId !== NONE_SENTINEL ? pipelinePresetId : undefined,
    };
  };

  const createSingleMutation = useMutation({
    mutationFn: () =>
      createDirectDownload({
        data: {
          url: url.trim(),
          name: name.trim() || undefined,
          ...buildSharedOptions(),
        },
      }),
    onSuccess: () => {
      void invalidateDirectDownloadQueries(queryClient);
      toast.success(i18n._(msg`Download started`));
      resetForm();
      onOpenChange(false);
    },
    onError: (err) => {
      toast.error(errorMessage(err, i18n._(msg`Failed to start download`)));
    },
  });

  const createBatchMutation = useMutation({
    mutationFn: () => {
      const urls = parseBatchUrlLines(batchUrls);
      const shared = buildSharedOptions();
      return createDirectDownloadsBatch({
        data: {
          items: urls.map((itemUrl) => ({
            url: itemUrl,
            ...shared,
          })),
        },
      });
    },
    onSuccess: (res) => {
      void invalidateDirectDownloadQueries(queryClient);
      if (res.failed === 0) {
        toast.success(i18n._(msg`Started ${res.succeeded} download(s)`));
      } else {
        toast.warning(
          i18n._(
            msg`Started ${res.succeeded} download(s), ${res.failed} failed`,
          ),
        );
      }
      resetForm();
      onOpenChange(false);
    },
    onError: (err) => {
      toast.error(
        errorMessage(err, i18n._(msg`Failed to start batch downloads`)),
      );
    },
  });

  const isSubmitting =
    createSingleMutation.isPending || createBatchMutation.isPending;
  const parsedBatchCount = useMemo(
    () => parseBatchUrlLines(batchUrls).length,
    [batchUrls],
  );

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!validateHeadersBeforeRequest()) return;
    if (mode === 'single') {
      if (!url.trim()) {
        toast.error(i18n._(msg`Please enter a stream URL`));
        return;
      }
      createSingleMutation.mutate();
    } else {
      if (parsedBatchCount === 0) {
        toast.error(i18n._(msg`Please enter at least one stream URL`));
        return;
      }
      if (parsedBatchCount > 50) {
        toast.error(i18n._(msg`A batch can contain at most 50 URLs`));
        return;
      }
      createBatchMutation.mutate();
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-xl max-h-[90vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Download className="h-5 w-5 text-primary" />
            <Trans>New Download</Trans>
          </DialogTitle>
          <DialogDescription>
            <Trans>
              Download a live or VOD FLV or HLS (M3U8) stream directly without
              creating a monitored streamer.
            </Trans>
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="space-y-4">
          <Tabs
            value={mode}
            onValueChange={(v) => setMode(v as 'single' | 'batch')}
          >
            <TabsList className="grid w-full grid-cols-2">
              <TabsTrigger value="single">
                <Trans>Single URL</Trans>
              </TabsTrigger>
              <TabsTrigger value="batch">
                <Trans>Batch URLs</Trans>
              </TabsTrigger>
            </TabsList>

            <TabsContent value="single" className="space-y-4 pt-2">
              <div className="space-y-1.5">
                <Label htmlFor="direct-url">
                  <Trans context="direct-download">Stream URL</Trans>
                </Label>
                <div className="flex gap-2">
                  <Input
                    id="direct-url"
                    placeholder="https://example.com/live/stream.m3u8"
                    value={url}
                    onChange={(e) => {
                      setUrl(e.target.value);
                      if (probeResult) setProbeResult(null);
                    }}
                    disabled={isSubmitting}
                    className="font-mono text-xs"
                  />
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => {
                      if (!validateHeadersBeforeRequest()) return;
                      probeMutation.mutate();
                    }}
                    disabled={
                      !url.trim() || probeMutation.isPending || isSubmitting
                    }
                    className="shrink-0 gap-1.5"
                  >
                    {probeMutation.isPending ? (
                      <Loader2 className="h-4 w-4 animate-spin" />
                    ) : (
                      <Search className="h-4 w-4" />
                    )}
                    <Trans>Probe</Trans>
                  </Button>
                </div>
              </div>

              {probeResult && (
                <div className="rounded-lg border border-primary/25 bg-primary/5 p-3 space-y-2.5 text-xs">
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge variant="default" className="uppercase">
                      {probeResult.format}
                    </Badge>
                    {probeResult.is_live === true && (
                      <Badge
                        variant="destructive"
                        className="gap-1 font-medium"
                      >
                        <Radio className="h-3 w-3" />
                        <Trans>Live</Trans>
                      </Badge>
                    )}
                    {probeResult.is_live === false && (
                      <Badge variant="secondary" className="gap-1">
                        <Video className="h-3 w-3" />
                        <Trans>VOD</Trans>
                      </Badge>
                    )}
                    {probeResult.content_type && (
                      <span className="text-muted-foreground font-mono">
                        {probeResult.content_type}
                      </span>
                    )}
                    {probeResult.content_length != null &&
                      probeResult.content_length > 0 && (
                        <span className="text-muted-foreground">
                          {formatBytes(probeResult.content_length)}
                        </span>
                      )}
                  </div>

                  {probeResult.variants.length > 0 && (
                    <div className="space-y-1.5">
                      <p className="text-muted-foreground font-medium">
                        <Trans>
                          Detected HLS variants (click to select a specific
                          stream):
                        </Trans>
                      </p>
                      <div className="flex flex-wrap gap-1.5">
                        <Button
                          type="button"
                          size="sm"
                          variant={
                            url.trim() === probeResult.final_url
                              ? 'default'
                              : 'outline'
                          }
                          className="h-7 px-2 text-xs"
                          onClick={() => {
                            setUrl(probeResult.final_url);
                            setFormat('hls');
                          }}
                        >
                          <Sparkles className="h-3 w-3 mr-1" />
                          <Trans>Auto (Best)</Trans>
                        </Button>
                        {probeResult.variants.map((variant, idx) => {
                          const label = variant.resolution
                            ? `${variant.resolution} · ${Math.round(variant.bandwidth / 1000)} kbps`
                            : `${Math.round(variant.bandwidth / 1000)} kbps`;
                          return (
                            <Button
                              key={`${variant.url}-${idx}`}
                              type="button"
                              size="sm"
                              variant={
                                url.trim() === variant.url
                                  ? 'default'
                                  : 'outline'
                              }
                              className="h-7 px-2 text-xs font-mono"
                              onClick={() => {
                                setUrl(variant.url);
                                setFormat('hls');
                              }}
                            >
                              {label}
                            </Button>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </div>
              )}

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor="direct-name">
                    <Trans>Name (Optional)</Trans>
                  </Label>
                  <Input
                    id="direct-name"
                    placeholder={i18n._(msg`Derived from URL if empty`)}
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    disabled={isSubmitting}
                  />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="direct-format">
                    <Trans>Stream Format</Trans>
                  </Label>
                  <Select
                    value={format}
                    onValueChange={(v) => setFormat(v as DirectStreamFormat)}
                    disabled={isSubmitting}
                  >
                    <SelectTrigger id="direct-format">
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
              </div>
            </TabsContent>

            <TabsContent value="batch" className="space-y-3 pt-2">
              <div className="space-y-1.5">
                <Label htmlFor="direct-batch-urls">
                  <Trans>Stream URLs (one per line, up to 50)</Trans>
                </Label>
                <Textarea
                  id="direct-batch-urls"
                  rows={5}
                  placeholder={
                    'https://example.com/stream1.flv\nhttps://example.com/stream2.m3u8'
                  }
                  value={batchUrls}
                  onChange={(e) => setBatchUrls(e.target.value)}
                  disabled={isSubmitting}
                  className="font-mono text-xs"
                />
                <p className="text-xs text-muted-foreground">
                  <Trans>{parsedBatchCount} URL(s) ready</Trans>
                </p>
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="direct-batch-format">
                  <Trans>Stream Format</Trans>
                </Label>
                <Select
                  value={format}
                  onValueChange={(v) => setFormat(v as DirectStreamFormat)}
                  disabled={isSubmitting}
                >
                  <SelectTrigger id="direct-batch-format">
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
            </TabsContent>
          </Tabs>

          {/* Headers & Proxy */}
          <Collapsible
            open={networkOpen}
            onOpenChange={setNetworkOpen}
            className="rounded-lg border border-border/60"
          >
            <CollapsibleTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                className="w-full justify-between px-3 py-2 h-10 text-xs font-semibold uppercase tracking-wider text-muted-foreground hover:text-foreground"
              >
                <span className="flex items-center gap-2">
                  <Shield className="h-3.5 w-3.5" />
                  <Trans>Headers & Proxy</Trans>
                </span>
                <ChevronDown
                  className={cn(
                    'h-4 w-4 transition-transform',
                    networkOpen && 'rotate-180',
                  )}
                />
              </Button>
            </CollapsibleTrigger>
            <CollapsibleContent className="space-y-4 px-3 pb-3 pt-1">
              <HeadersEditor
                quick={quickHeaders}
                onQuickChange={setQuickHeaders}
                rows={headerRows}
                onRowsChange={setHeaderRows}
                disabled={isSubmitting}
              />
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
            </CollapsibleContent>
          </Collapsible>

          {/* Engine, Output & Post-processing */}
          <Collapsible
            open={outputOpen}
            onOpenChange={setOutputOpen}
            className="rounded-lg border border-border/60"
          >
            <CollapsibleTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                className="w-full justify-between px-3 py-2 h-10 text-xs font-semibold uppercase tracking-wider text-muted-foreground hover:text-foreground"
              >
                <span className="flex items-center gap-2">
                  <Settings2 className="h-3.5 w-3.5" />
                  <Trans>Engine, Output & Workflow</Trans>
                </span>
                <ChevronDown
                  className={cn(
                    'h-4 w-4 transition-transform',
                    outputOpen && 'rotate-180',
                  )}
                />
              </Button>
            </CollapsibleTrigger>
            <CollapsibleContent className="space-y-3 px-3 pb-3 pt-1">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label className="text-xs">
                    <Trans>Download Engine</Trans>
                  </Label>
                  <Select
                    value={engineId}
                    onValueChange={handleEngineChange}
                    disabled={isSubmitting}
                  >
                    <SelectTrigger className="h-9 text-xs">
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

                <div className="space-y-1.5">
                  <Label className="text-xs">
                    <Trans>Output Format</Trans>
                  </Label>
                  <Select
                    value={usingFfmpeg ? outputFormat : DEFAULT_SENTINEL}
                    onValueChange={setOutputFormat}
                    disabled={isSubmitting || !usingFfmpeg}
                  >
                    <SelectTrigger className="h-9 text-xs">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={DEFAULT_SENTINEL}>
                        <Trans>Automatic (match stream)</Trans>
                      </SelectItem>
                      <SelectItem value="flv">FLV</SelectItem>
                      <SelectItem value="ts">TS</SelectItem>
                      <SelectItem value="mp4">MP4</SelectItem>
                      <SelectItem value="mkv">MKV</SelectItem>
                    </SelectContent>
                  </Select>
                  {!usingFfmpeg && (
                    <p className="text-[11px] text-muted-foreground">
                      <Trans>
                        Container override applies to FFmpeg engines. Mesio
                        writes the native stream format.
                      </Trans>
                    </p>
                  )}
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label className="text-xs">
                    <Trans>Output Folder (Optional)</Trans>
                  </Label>
                  <Input
                    placeholder={i18n._(msg`Uses Global Output Folder`)}
                    value={outputDir}
                    onChange={(e) => setOutputDir(e.target.value)}
                    disabled={isSubmitting}
                    className="h-9 text-xs font-mono"
                  />
                </div>
                {mode === 'single' && (
                  <div className="space-y-1.5">
                    <Label className="text-xs">
                      <Trans>Filename (Optional)</Trans>
                    </Label>
                    <Input
                      placeholder={i18n._(msg`Auto-generated if empty`)}
                      value={outputFilename}
                      onChange={(e) => setOutputFilename(e.target.value)}
                      disabled={isSubmitting}
                      className="h-9 text-xs font-mono"
                    />
                  </div>
                )}
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label className="text-xs">
                    <Trans>Max Segment Duration (seconds)</Trans>
                  </Label>
                  <Input
                    type="number"
                    min={0}
                    placeholder="0"
                    value={maxSegmentDurationSecs}
                    onChange={(e) => setMaxSegmentDurationSecs(e.target.value)}
                    disabled={isSubmitting}
                    className="h-9 text-xs"
                  />
                </div>
                <div className="space-y-1.5">
                  <Label className="text-xs">
                    <Trans>Max Segment Size (MB)</Trans>
                  </Label>
                  <Input
                    type="number"
                    min={0}
                    step="any"
                    placeholder="0"
                    value={maxSegmentSizeMb}
                    onChange={(e) => setMaxSegmentSizeMb(e.target.value)}
                    disabled={isSubmitting}
                    className="h-9 text-xs"
                  />
                </div>
              </div>

              <div className="space-y-1.5">
                <Label className="text-xs">
                  <Trans>Post-processing Workflow (Optional)</Trans>
                </Label>
                <Select
                  value={pipelinePresetId}
                  onValueChange={setPipelinePresetId}
                  disabled={isSubmitting}
                >
                  <SelectTrigger className="h-9 text-xs">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value={NONE_SENTINEL}>
                      <Trans>None</Trans>
                    </SelectItem>
                    {workflows.map((wf) => (
                      <SelectItem key={wf.id} value={wf.id}>
                        {wf.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </CollapsibleContent>
          </Collapsible>

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
              disabled={isSubmitting}
            >
              <Trans>Cancel</Trans>
            </Button>
            <Button type="submit" disabled={isSubmitting} className="gap-2">
              {isSubmitting ? (
                <Loader2 className="h-4 w-4 animate-spin" />
              ) : (
                <Download className="h-4 w-4" />
              )}
              {mode === 'single' ? (
                <Trans>Start Download</Trans>
              ) : (
                <Trans>Start Batch</Trans>
              )}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
