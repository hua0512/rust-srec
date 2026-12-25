import { type RefObject, useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ChevronDown,
  Download,
  Link2,
  Loader2,
  Radio,
  Search,
  Settings2,
  Shield,
  SlidersHorizontal,
  Sparkles,
  Video,
  X,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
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
  GLOBAL_ROUTE_INHERIT,
  ProxyRoutePicker,
  isFfmpegEngine,
} from '@/components/config/shared/proxy-route-picker';
import { HeadersEditor } from '@/components/downloads/headers-editor';
import {
  BatchFailureList,
  type BatchFailure,
} from '@/components/shared/batch-failure-list';
import {
  MAX_CUSTOM_HEADERS,
  buildCustomHeaders,
  countFilledQuickHeaders,
  findIncompleteHeaderRowIndex,
  parseBatchUrlLines,
  type CustomHeaderRow,
  type QuickHeaderValues,
} from '@/lib/direct-download-headers';
import { formatBytes } from '@/lib/format';
import { errorMessage } from '@/lib/api-error';
import { usePageHold } from '@/lib/page-hold';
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
  type ProxyRoute,
} from '@/api/schemas';

const DEFAULT_SENTINEL = '__default__';
const NONE_SENTINEL = '__none__';

export interface QuickDownloadBarProps {
  inputRef?: RefObject<HTMLInputElement | null>;
  batchOpen: boolean;
  onBatchOpenChange: (open: boolean) => void;
}

export function QuickDownloadBar({
  inputRef,
  batchOpen,
  onBatchOpenChange,
}: QuickDownloadBarProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const [url, setUrl] = useState('');
  const [batchUrls, setBatchUrls] = useState('');
  const [batchFailures, setBatchFailures] = useState<BatchFailure[]>([]);
  const [name, setName] = useState('');
  /** The name the last probe filled in, which only fits the URL it probed. */
  const [suggestedName, setSuggestedName] = useState('');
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
  const [optionsOpen, setOptionsOpen] = useState(false);

  const loadAdvancedData = optionsOpen || batchOpen;

  const { data: engines } = useQuery({
    ...enginesQueryOptions,
    enabled: loadAdvancedData,
  });

  const { data: workflowsData } = useQuery({
    queryKey: queryKeys.pipeline.workflows.list({ limit: 100 }),
    queryFn: () => listPipelinePresets({ data: { limit: 100 } }),
    enabled: loadAdvancedData,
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

  const usingFfmpeg = isFfmpegEngine(
    engineId !== DEFAULT_SENTINEL ? engineId : undefined,
    engines,
  );

  const activeOptionCount = useMemo(() => {
    let count = countFilledQuickHeaders(quickHeaders);
    count += headerRows.filter(
      (row) => row.key.trim().length > 0 && row.value.trim().length > 0,
    ).length;
    if (name.trim()) count += 1;
    if (proxyRoute.kind !== 'inherit') count += 1;
    if (engineId !== DEFAULT_SENTINEL) count += 1;
    if (usingFfmpeg && outputFormat !== DEFAULT_SENTINEL) count += 1;
    if (outputDir.trim()) count += 1;
    if (outputFilename.trim()) count += 1;
    if (Number.parseInt(maxSegmentDurationSecs.trim(), 10) > 0) count += 1;
    if (Number.parseFloat(maxSegmentSizeMb.trim()) > 0) count += 1;
    if (pipelinePresetId !== NONE_SENTINEL) count += 1;
    return count;
  }, [
    quickHeaders,
    headerRows,
    name,
    proxyRoute.kind,
    engineId,
    usingFfmpeg,
    outputFormat,
    outputDir,
    outputFilename,
    maxSegmentDurationSecs,
    maxSegmentSizeMb,
    pipelinePresetId,
  ]);

  // The fields of a closed section are not in the page, but keep their values.
  usePageHold(
    url !== '' ||
      batchUrls !== '' ||
      batchFailures.length > 0 ||
      format !== 'auto' ||
      headerRows.length > 0 ||
      activeOptionCount > 0,
  );

  const resetForm = () => {
    setUrl('');
    setBatchUrls('');
    setBatchFailures([]);
    setName('');
    setSuggestedName('');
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
    probeMutation.reset();
  };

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
      setOptionsOpen(true);
      return false;
    }
    const headers = buildCustomHeaders(quickHeaders, headerRows);
    if (headers && Object.keys(headers).length > MAX_CUSTOM_HEADERS) {
      toast.error(
        i18n._(msg`At most ${MAX_CUSTOM_HEADERS} custom headers are allowed`),
      );
      setOptionsOpen(true);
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
  });
  const probeResult = probeMutation.data;

  // The outcome is handled per call rather than on the mutation, so that a
  // probe still running when `reset` detaches it is dropped.
  const probe = () =>
    probeMutation.mutate(undefined, {
      onSuccess: (data) => {
        if (data.suggested_name) {
          setName((current) =>
            current.trim() ? current : data.suggested_name,
          );
          setSuggestedName(data.suggested_name);
        }
        toast.success(
          i18n._(msg`Detected ${data.format.toUpperCase()} stream`),
        );
      },
      onError: (err) => {
        toast.error(errorMessage(err, i18n._(msg`Failed to probe stream URL`)));
      },
    });

  const handleUrlChange = (next: string) => {
    setUrl(next);
    probeMutation.reset();
    if (name === suggestedName) setName('');
    setSuggestedName('');
    if (batchOpen) onBatchOpenChange(false);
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
      setOptionsOpen(false);
    },
    onError: (err) => {
      toast.error(errorMessage(err, i18n._(msg`Failed to start download`)));
    },
  });

  const createBatchMutation = useMutation({
    mutationFn: () => {
      const urls = parseBatchUrlLines(batchUrls);
      const { output_filename: _omitFilename, ...shared } =
        buildSharedOptions();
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
      if (res.failed > 0) {
        // The rejected URLs stay in the box with the options they were sent
        // with, ready to be corrected and started again.
        const failures = res.results.filter((result) => !result.success);
        setBatchFailures(failures);
        setBatchUrls(failures.map((failure) => failure.url).join('\n'));
        toast.warning(
          i18n._(
            msg`Started ${res.succeeded} download(s), ${res.failed} failed`,
          ),
        );
        return;
      }
      toast.success(i18n._(msg`Started ${res.succeeded} download(s)`));
      resetForm();
      onBatchOpenChange(false);
      setOptionsOpen(false);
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
    if (batchOpen) {
      if (parsedBatchCount === 0) {
        toast.error(i18n._(msg`Please enter at least one stream URL`));
        return;
      }
      if (parsedBatchCount > 50) {
        toast.error(i18n._(msg`A batch can contain at most 50 URLs`));
        return;
      }
      createBatchMutation.mutate();
      return;
    }
    if (!url.trim()) {
      toast.error(i18n._(msg`Please enter a stream URL`));
      return;
    }
    createSingleMutation.mutate();
  };

  return (
    <form
      onSubmit={handleSubmit}
      className={cn(cardSurfaceVariants(), 'p-3 space-y-3')}
    >
      {/* Single-line quick capture row */}
      <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
        <div className="relative flex flex-1 min-w-0 items-center">
          <Link2
            className="pointer-events-none absolute left-3 h-4 w-4 text-muted-foreground"
            aria-hidden="true"
          />
          <Input
            ref={inputRef}
            id="direct-url"
            aria-label={i18n._(
              msg({ context: 'direct-download', message: 'Stream URL' }),
            )}
            placeholder={i18n._(
              msg`Paste an FLV or HLS (M3U8) stream URL and press Enter...`,
            )}
            value={url}
            onChange={(e) => handleUrlChange(e.target.value)}
            disabled={isSubmitting}
            className="h-10 pl-9 pr-24 font-mono text-xs bg-background/80"
          />
          <div className="absolute right-1.5">
            <Select
              value={format}
              onValueChange={(v) => setFormat(v as DirectStreamFormat)}
              disabled={isSubmitting}
            >
              <SelectTrigger
                aria-label={i18n._(msg`Stream Format`)}
                className="h-7 w-[78px] border-border/60 bg-muted/60 px-2 font-mono text-[10px] font-semibold uppercase shadow-none"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                <SelectItem value="auto">
                  <Trans>Auto-detect</Trans>
                </SelectItem>
                <SelectItem value="flv">FLV</SelectItem>
                <SelectItem value="hls">HLS (M3U8)</SelectItem>
              </SelectContent>
            </Select>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2 sm:shrink-0 sm:flex-nowrap">
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-10 flex-1 sm:flex-initial gap-1.5 px-2.5 sm:px-3"
            onClick={() => {
              if (!validateHeadersBeforeRequest()) return;
              probe();
            }}
            disabled={
              batchOpen ||
              !url.trim() ||
              probeMutation.isPending ||
              isSubmitting
            }
          >
            {probeMutation.isPending ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Search className="h-3.5 w-3.5" />
            )}
            <Trans>Probe</Trans>
          </Button>

          <Button
            type="button"
            variant={optionsOpen ? 'secondary' : 'outline'}
            size="sm"
            className={cn(
              'h-10 flex-1 sm:flex-initial gap-1.5 px-2.5 sm:px-3',
              optionsOpen && 'border-primary/40 text-primary',
            )}
            onClick={() => setOptionsOpen((prev) => !prev)}
            aria-expanded={optionsOpen}
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            <Trans>Options</Trans>
            {activeOptionCount > 0 && (
              <span className="inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-primary/15 px-1 font-mono text-[10px] font-semibold text-primary">
                {activeOptionCount}
              </span>
            )}
            <ChevronDown
              className={cn(
                'h-3.5 w-3.5 opacity-60 transition-transform duration-200',
                optionsOpen && 'rotate-180',
              )}
            />
          </Button>

          {!batchOpen && (
            <Button
              type="submit"
              size="sm"
              disabled={isSubmitting}
              className="h-10 flex-1 sm:flex-initial gap-1.5 px-3 sm:px-4"
            >
              {isSubmitting ? (
                <Loader2 className="h-4 w-4 animate-spin" />
              ) : (
                <Download className="h-4 w-4" />
              )}
              <Trans>Start Download</Trans>
            </Button>
          )}
        </div>
      </div>

      {/* Inline Probe result */}
      {probeResult && !batchOpen && (
        <div className="rounded-xl border border-primary/25 bg-primary/5 p-3 space-y-2.5 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <Badge variant="default" className="uppercase font-mono">
                {probeResult.format}
              </Badge>
              {probeResult.is_live === true && (
                <Badge variant="destructive" className="gap-1 font-medium">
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
                <span className="font-mono text-muted-foreground">
                  {probeResult.content_type}
                </span>
              )}
              {probeResult.content_length != null &&
                probeResult.content_length > 0 && (
                  <span className="font-mono text-muted-foreground">
                    {formatBytes(probeResult.content_length)}
                  </span>
                )}
            </div>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="h-6 w-6 text-muted-foreground hover:text-foreground"
              onClick={() => probeMutation.reset()}
              aria-label={i18n._(msg`Close probe details`)}
            >
              <X className="h-3.5 w-3.5" />
            </Button>
          </div>

          {probeResult.variants.length > 0 && (
            <div className="space-y-1.5">
              <p className="font-medium text-muted-foreground">
                <Trans>
                  Detected HLS variants (click to select a specific stream):
                </Trans>
              </p>
              <div className="flex flex-wrap gap-1.5">
                <Button
                  type="button"
                  size="sm"
                  variant={
                    url.trim() === probeResult.final_url ? 'default' : 'outline'
                  }
                  className="h-7 rounded-full px-2.5 text-xs"
                  onClick={() => {
                    setUrl(probeResult.final_url);
                    setFormat('hls');
                  }}
                >
                  <Sparkles className="mr-1 h-3 w-3" />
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
                        url.trim() === variant.url ? 'default' : 'outline'
                      }
                      className="h-7 rounded-full px-2.5 text-xs font-mono"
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

      {/* Batch URLs drawer */}
      {batchOpen && (
        <div className="border-t border-border/50 pt-3 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <Label htmlFor="direct-batch-urls" className="text-xs font-medium">
              <Trans>Stream URLs (one per line, up to 50)</Trans>
            </Label>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-6 px-2 text-xs text-muted-foreground"
              onClick={() => onBatchOpenChange(false)}
            >
              <Trans>Cancel</Trans>
            </Button>
          </div>
          <Textarea
            id="direct-batch-urls"
            rows={4}
            placeholder={
              'https://example.com/stream1.flv\nhttps://example.com/stream2.m3u8'
            }
            value={batchUrls}
            onChange={(e) => {
              setBatchUrls(e.target.value);
              setBatchFailures([]);
            }}
            disabled={isSubmitting}
            className="font-mono text-xs bg-background/80"
          />
          <BatchFailureList failures={batchFailures} />
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-xs text-muted-foreground">
              <Trans>{parsedBatchCount} URL(s) ready</Trans>
            </p>
            <Button
              type="submit"
              size="sm"
              disabled={isSubmitting}
              className="gap-1.5"
            >
              {isSubmitting ? (
                <Loader2 className="h-4 w-4 animate-spin" />
              ) : (
                <Download className="h-4 w-4" />
              )}
              <Trans>Start Batch</Trans>
            </Button>
          </div>
        </div>
      )}

      {/* Collapsible Options drawer */}
      {optionsOpen && (
        <div className="border-t border-border/50 pt-3 space-y-4">
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            {/* Headers & Proxy */}
            <div className="space-y-3 rounded-xl border border-border/50 bg-background/50 p-3.5">
              <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                <Shield className="h-3.5 w-3.5" />
                <Trans>Headers & Proxy</Trans>
              </div>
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
            </div>

            {/* Engine, Output & Workflow */}
            <div className="space-y-3 rounded-xl border border-border/50 bg-background/50 p-3.5">
              <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                <Settings2 className="h-3.5 w-3.5" />
                <Trans>Engine, Output & Workflow</Trans>
              </div>

              {!batchOpen && (
                <div className="space-y-1.5">
                  <Label htmlFor="direct-name" className="text-xs">
                    <Trans>Name (Optional)</Trans>
                  </Label>
                  <Input
                    id="direct-name"
                    placeholder={i18n._(msg`Derived from URL if empty`)}
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    disabled={isSubmitting}
                    className="h-9 text-xs"
                  />
                </div>
              )}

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
                {!batchOpen && (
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
            </div>
          </div>
        </div>
      )}
    </form>
  );
}
