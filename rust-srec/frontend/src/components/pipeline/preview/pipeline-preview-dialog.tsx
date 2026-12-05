import { type ReactNode, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { Plural, Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  CloudUpload,
  Film,
  FlaskConical,
  HardDrive,
  HelpCircle,
  Loader2,
  MessageSquareOff,
  Trash2,
} from 'lucide-react';
import { queryKeys } from '@/api/query-keys';
import type {
  DagStepDefinition,
  PipelinePreviewResponse,
  PreviewFileBucket,
  PreviewPipelineDraft,
  PreviewStage,
  PreviewStageDisabledReason,
  PreviewStep,
} from '@/api/schemas';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { formatBytes } from '@/lib/format';
import { cn } from '@/lib/utils';
import { listSessions } from '@/server/functions/sessions';
import { previewPipeline } from '@/server/functions/pipeline';
import { getJobPresetName } from '@/components/pipeline/presets/default-presets-i18n';
import { getProcessorDefinition } from '@/components/pipeline/presets/processors/registry';
import { skipReasonText } from '@/components/pipeline/skip-reasons';
import {
  kindLabel,
  STAGE_LABELS,
  STAGE_TITLES,
} from '@/components/pipeline/stage-fit';
import { STAGE_VISUALS } from '@/components/pipeline/stage-visuals';
import {
  issueText,
  toolName,
} from '@/components/pipeline/workflows/issue-text';

export interface PreviewStageDrafts {
  segment: DagStepDefinition[];
  paired: DagStepDefinition[];
  session: DagStepDefinition[];
}

export interface PipelinePreviewDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  streamerId: string;
  stages: PreviewStageDrafts;
  recordDanmu?: boolean;
  /** Set to false while inherited stages are still loading to avoid a premature request. */
  draftReady?: boolean;
  /** When inherited parent layers could not be loaded client-side, omit `draft` so the backend resolves the saved effective config. */
  useSavedConfig?: boolean;
}

function formatDateTime(value: string | number, locale: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return String(value);
  return new Intl.DateTimeFormat(locale, {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  }).format(date);
}

function stepLabel(step: PreviewStep, i18n: I18n): string {
  if (step.preset_name) {
    return getJobPresetName(
      { id: step.preset_name, name: step.preset_name },
      i18n,
    );
  }
  const def = getProcessorDefinition(step.processor);
  return def ? i18n._(def.label) : step.processor;
}

function disabledReasonText(
  reason: PreviewStageDisabledReason,
  i18n: I18n,
): string {
  switch (reason) {
    case 'record_danmu_off':
      return i18n._(
        msg`Skipped because “Record Danmu” is off for this configuration.`,
      );
    case 'platform_unsupported':
      return i18n._(msg`Skipped because this platform does not provide chat.`);
    case 'no_chat_files':
      return i18n._(msg`Skipped because this stream recorded no chat files.`);
  }
}

function bucketText(bucket: PreviewFileBucket, i18n: I18n): string {
  const fmt = bucket.format.trim();
  const label = fmt ? fmt.toUpperCase() : kindLabel(i18n, bucket.kind);
  return `${bucket.count} × ${label}`;
}

function buildDraft(
  stages: PreviewStageDrafts,
  recordDanmu: boolean | undefined,
): PreviewPipelineDraft {
  return {
    segment_pipeline:
      stages.segment.length > 0
        ? { name: 'preview-segment', steps: stages.segment }
        : null,
    paired_pipeline:
      stages.paired.length > 0
        ? { name: 'preview-paired', steps: stages.paired }
        : null,
    session_pipeline:
      stages.session.length > 0
        ? { name: 'preview-session', steps: stages.session }
        : null,
    record_danmu: recordDanmu ?? null,
  };
}

/**
 * Dry-run preview modal simulating the streamer's current effective (including
 * unsaved) post-processing stages against a past recording without creating
 * jobs or modifying files on disk.
 */
export function PipelinePreviewDialog({
  open,
  onOpenChange,
  streamerId,
  stages,
  recordDanmu,
  draftReady = true,
  useSavedConfig = false,
}: PipelinePreviewDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-3xl max-h-[85vh] flex flex-col overflow-hidden">
        {open && (
          <PipelinePreviewDialogBody
            streamerId={streamerId}
            stages={stages}
            recordDanmu={recordDanmu}
            draftReady={draftReady}
            useSavedConfig={useSavedConfig}
            onClose={() => onOpenChange(false)}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}

function PipelinePreviewDialogBody({
  streamerId,
  stages,
  recordDanmu,
  draftReady,
  useSavedConfig,
  onClose,
}: {
  streamerId: string;
  stages: PreviewStageDrafts;
  recordDanmu?: boolean;
  draftReady: boolean;
  useSavedConfig: boolean;
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(
    null,
  );

  const sessionsQuery = useQuery({
    queryKey: queryKeys.sessions.list({ streamer_id: streamerId, limit: 20 }),
    queryFn: () =>
      listSessions({ data: { streamer_id: streamerId, limit: 20 } }),
  });

  const sessions = sessionsQuery.data?.items ?? [];
  const activeSessionId =
    selectedSessionId && sessions.some((s) => s.id === selectedSessionId)
      ? selectedSessionId
      : (sessions[0]?.id ?? null);

  const draft = useMemo(
    () => (useSavedConfig ? undefined : buildDraft(stages, recordDanmu)),
    [stages, recordDanmu, useSavedConfig],
  );
  const draftKey = useMemo(
    () => (draft ? JSON.stringify(draft) : 'saved'),
    [draft],
  );

  const previewQuery = useQuery({
    queryKey: queryKeys.pipeline.preview(streamerId, activeSessionId, draftKey),
    queryFn: () =>
      previewPipeline({
        data: {
          streamer_id: streamerId,
          session_id: activeSessionId,
          ...(draft ? { draft } : {}),
        },
      }),
    enabled: Boolean(activeSessionId) && draftReady,
    staleTime: 0,
  });

  const preview = previewQuery.data;
  const noSessions = !sessionsQuery.isLoading && sessions.length === 0;

  return (
    <>
      <DialogHeader>
        <div className="flex flex-wrap items-center gap-2 pr-6">
          <DialogTitle className="flex items-center gap-2">
            <FlaskConical className="h-4 w-4 text-primary" />
            <Trans>Preview with last stream</Trans>
          </DialogTitle>
          <Badge variant="secondary" className="text-[11px] font-normal">
            <Trans>Dry run · nothing will be changed</Trans>
          </Badge>
        </div>
        <DialogDescription>
          <Trans>
            Simulates your current steps (including unsaved edits) against a
            past recording to show what would run, skip, upload, or be removed.
          </Trans>
        </DialogDescription>
      </DialogHeader>

      <div className="flex-1 min-h-0 overflow-y-auto overscroll-contain space-y-4 pr-1">
        {sessionsQuery.isLoading ? (
          <div className="flex items-center justify-center gap-2 py-12 text-sm text-muted-foreground">
            <Loader2 className="h-4 w-4 animate-spin" />
            <Trans>Loading past streams…</Trans>
          </div>
        ) : sessionsQuery.isError ? (
          <Alert variant="destructive">
            <AlertTriangle className="h-4 w-4" />
            <AlertTitle>
              <Trans>Could not load past streams</Trans>
            </AlertTitle>
            <AlertDescription className="text-xs">
              {sessionsQuery.error instanceof Error
                ? sessionsQuery.error.message
                : i18n._(msg`Please try again.`)}
            </AlertDescription>
          </Alert>
        ) : noSessions ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-border/60 bg-muted/15 py-10 px-6 text-center space-y-2">
            <Film className="h-7 w-7 text-muted-foreground/50" />
            <p className="text-sm font-medium">
              <Trans>No past streams recorded yet</Trans>
            </p>
            <p className="text-xs text-muted-foreground max-w-sm">
              <Trans>
                Once this streamer has at least one recorded stream, you can
                simulate your post-processing steps against its real files here.
              </Trans>
            </p>
          </div>
        ) : (
          <>
            {/* Session picker */}
            <div className="flex flex-col sm:flex-row sm:items-center gap-2 rounded-xl border border-border/60 bg-muted/20 p-3">
              <span className="text-xs font-medium text-muted-foreground shrink-0">
                <Trans>Preview stream</Trans>
              </span>
              <Select
                value={activeSessionId ?? ''}
                onValueChange={(value) => setSelectedSessionId(value)}
              >
                <SelectTrigger
                  className="h-8 text-xs flex-1 min-w-0 bg-background"
                  aria-label={i18n._(msg`Select a past stream to preview`)}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {sessions.map((session) => (
                    <SelectItem key={session.id} value={session.id}>
                      <span className="font-medium">
                        {formatDateTime(session.start_time, i18n.locale)}
                      </span>
                      {session.title && (
                        <span className="text-muted-foreground">
                          {' · '}
                          {session.title}
                        </span>
                      )}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            {!draftReady || previewQuery.isLoading ? (
              <div className="flex items-center justify-center gap-2 py-10 text-sm text-muted-foreground">
                <Loader2 className="h-4 w-4 animate-spin" />
                <Trans>Running dry-run simulation…</Trans>
              </div>
            ) : previewQuery.isError ? (
              <Alert variant="destructive">
                <AlertTriangle className="h-4 w-4" />
                <AlertTitle>
                  <Trans>Preview failed</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs">
                  {previewQuery.error instanceof Error
                    ? previewQuery.error.message
                    : i18n._(msg`Could not simulate this stream.`)}
                </AlertDescription>
              </Alert>
            ) : preview ? (
              <PreviewResultContent preview={preview} />
            ) : null}
          </>
        )}
      </div>

      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          <Trans>Close</Trans>
        </Button>
      </DialogFooter>
    </>
  );
}

function PreviewResultContent({
  preview,
}: {
  preview: PipelinePreviewResponse;
}) {
  const { i18n } = useLingui();
  const missingToolsLabel = preview.missing_tools.map(toolName).join(', ');

  return (
    <div className="space-y-4">
      {/* Stream facts strip */}
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 rounded-xl border border-border/50 bg-card-surface px-3.5 py-2.5 text-xs">
        <span className="font-medium text-foreground">
          {formatDateTime(preview.session_start_time, i18n.locale)}
        </span>
        {preview.session_title && (
          <span className="text-muted-foreground truncate max-w-[260px]">
            {preview.session_title}
          </span>
        )}
        <span className="text-muted-foreground">
          <Plural
            value={preview.segment_count}
            one="# video part"
            other="# video parts"
          />
        </span>
        <span className="text-muted-foreground">
          <Plural
            value={preview.chat_count}
            one="# chat file"
            other="# chat files"
          />
        </span>
        {preview.total_size_bytes > 0 && (
          <span className="text-muted-foreground font-mono text-[11px]">
            {formatBytes(preview.total_size_bytes)}
          </span>
        )}
      </div>

      {/* Missing tools warning */}
      {preview.missing_tools.length > 0 && (
        <Alert className="border-destructive/30 bg-destructive/5 text-destructive">
          <AlertTriangle className="h-4 w-4" />
          <AlertTitle className="text-xs font-semibold">
            <Trans>Missing tools on server</Trans>
          </AlertTitle>
          <AlertDescription className="text-xs">
            {preview.missing_tools.length === 1 ? (
              <Trans>
                These steps need {missingToolsLabel}, which was not found on the
                server.
              </Trans>
            ) : (
              <Trans>
                These steps need {missingToolsLabel}, which were not found on
                the server.
              </Trans>
            )}
          </AlertDescription>
        </Alert>
      )}

      {/* Final outcome summary first so the user immediately sees the bottom line */}
      <div className="rounded-xl border border-border/60 bg-muted/20 p-3.5 space-y-3">
        <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
          <Trans>Simulated outcome</Trans>
        </h4>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
          <OutcomeBucketCard
            icon={<HardDrive className="h-3.5 w-3.5 text-emerald-500" />}
            title={<Trans>Kept locally</Trans>}
            emptyText={<Trans>Nothing kept locally</Trans>}
            buckets={preview.kept_local}
            i18n={i18n}
          />

          {/* Uploaded / Copied */}
          <div className="rounded-lg border border-border/50 bg-background/70 p-2.5 space-y-1.5">
            <div className="flex items-center gap-1.5 font-medium text-foreground">
              <CloudUpload className="h-3.5 w-3.5 text-blue-500" />
              <Trans>Uploaded / Copied</Trans>
            </div>
            {preview.uploaded.length > 0 ? (
              <ul className="space-y-1">
                {preview.uploaded.map((upload) => (
                  <li
                    key={upload.destination}
                    className="text-[11px] leading-snug"
                  >
                    <span className="font-mono font-medium">
                      {upload.count} ×
                    </span>{' '}
                    <span
                      className="font-mono text-muted-foreground break-all"
                      title={upload.destination}
                    >
                      {upload.destination}
                    </span>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="text-[11px] text-muted-foreground">
                <Trans>No uploads or copies</Trans>
              </p>
            )}
          </div>

          <OutcomeBucketCard
            icon={<Trash2 className="h-3.5 w-3.5 text-destructive" />}
            title={<Trans>Removed locally</Trans>}
            emptyText={<Trans>Nothing removed</Trans>}
            buckets={preview.removed_local}
            destructive
            i18n={i18n}
          />
        </div>

        {preview.has_uncertain_steps && (
          <p className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
            <HelpCircle className="h-3.5 w-3.5 shrink-0" />
            <Trans>
              Custom command steps are simulated as pass-through because their
              outputs cannot be predicted without running them.
            </Trans>
          </p>
        )}
      </div>

      {/* Three lifecycle stages */}
      <div className="space-y-3">
        {preview.stages.map((stage) => (
          <StagePreviewCard key={stage.stage} stage={stage} />
        ))}
      </div>
    </div>
  );
}

function OutcomeBucketCard({
  icon,
  title,
  emptyText,
  buckets,
  destructive = false,
  i18n,
}: {
  icon: ReactNode;
  title: ReactNode;
  emptyText: ReactNode;
  buckets: readonly PreviewFileBucket[];
  destructive?: boolean;
  i18n: I18n;
}) {
  return (
    <div className="rounded-lg border border-border/50 bg-background/70 p-2.5 space-y-1.5">
      <div className="flex items-center gap-1.5 font-medium text-foreground">
        {icon}
        {title}
      </div>
      {buckets.length > 0 ? (
        <div className="flex flex-wrap gap-1.5">
          {buckets.map((bucket) => (
            <Badge
              key={`${bucket.kind}:${bucket.format}`}
              variant={destructive ? 'outline' : 'secondary'}
              className={cn(
                'text-[11px] font-mono',
                destructive &&
                  'border-destructive/30 text-destructive bg-destructive/5',
              )}
            >
              {bucketText(bucket, i18n)}
            </Badge>
          ))}
        </div>
      ) : (
        <p className="text-[11px] text-muted-foreground">{emptyText}</p>
      )}
    </div>
  );
}

function StagePreviewCard({ stage }: { stage: PreviewStage }) {
  const { i18n } = useLingui();
  const meta = STAGE_VISUALS[stage.stage];
  const StageIcon = meta.icon;
  const visibleIssues = stage.issues.filter(
    (issue) => issue.code !== 'tool_not_found' && issue.severity === 'warning',
  );

  return (
    <section
      aria-label={i18n._(STAGE_TITLES[stage.stage])}
      className={cn(
        'rounded-xl border border-border/60 bg-card-surface p-3.5 space-y-2.5',
        (!stage.configured || stage.disabled_reason) && 'opacity-80',
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <span
            className={cn(
              'inline-flex h-5 w-5 items-center justify-center rounded-md border text-[11px] font-bold shrink-0',
              meta.badgeClass,
            )}
          >
            {meta.number}
          </span>
          <StageIcon className="h-3.5 w-3.5 text-muted-foreground shrink-0" />
          <h4 className="text-xs font-semibold text-foreground">
            {i18n._(STAGE_LABELS[stage.stage])}
          </h4>
        </div>

        {!stage.configured ? (
          <Badge variant="outline" className="text-[10px] font-normal">
            <Trans>No actions</Trans>
          </Badge>
        ) : stage.disabled_reason ? (
          <Badge
            variant="outline"
            className="text-[10px] font-normal border-amber-500/30 text-amber-700 dark:text-amber-300 bg-amber-500/5 gap-1"
          >
            <MessageSquareOff className="h-3 w-3" />
            <Trans>Will not run</Trans>
          </Badge>
        ) : (
          <Badge variant="secondary" className="text-[10px] font-normal">
            {stage.stage === 'paired' ? (
              <Plural value={stage.invocations} one="# pair" other="# pairs" />
            ) : (
              <Plural value={stage.invocations} one="# run" other="# runs" />
            )}
          </Badge>
        )}
      </div>

      {stage.disabled_reason && (
        <p className="text-xs text-amber-700 dark:text-amber-300 bg-amber-500/10 border border-amber-500/20 rounded-lg px-2.5 py-1.5">
          {disabledReasonText(stage.disabled_reason, i18n)}
        </p>
      )}

      {stage.errors.length > 0 && (
        <div className="space-y-1 rounded-lg border border-destructive/30 bg-destructive/5 px-2.5 py-1.5 text-xs text-destructive">
          {stage.errors.map((err) => (
            <p key={err}>{err}</p>
          ))}
        </div>
      )}

      {visibleIssues.length > 0 && (
        <ul className="space-y-1 rounded-lg border border-amber-500/25 bg-amber-500/[0.07] px-2.5 py-1.5 text-[11px] text-amber-800 dark:text-amber-300">
          {visibleIssues.map((issue) => {
            const matchedStep = issue.step_id
              ? stage.steps.find((s) => s.id === issue.step_id)
              : undefined;
            const prefix = matchedStep
              ? stepLabel(matchedStep, i18n)
              : issue.step_id;
            return (
              <li
                key={`${issue.code}:${issue.step_id ?? ''}:${issue.message}`}
                className="flex items-start gap-1.5"
              >
                <AlertTriangle className="h-3 w-3 shrink-0 mt-0.5 text-amber-600 dark:text-amber-400" />
                <span>
                  {prefix && (
                    <span
                      className="font-semibold text-amber-900 dark:text-amber-200 mr-1.5"
                      title={issue.step_id ?? undefined}
                    >
                      {prefix}
                    </span>
                  )}
                  {issueText(i18n, issue)}
                </span>
              </li>
            );
          })}
        </ul>
      )}

      {stage.steps.length > 0 && (
        <div className="divide-y divide-border/40 rounded-lg border border-border/50 bg-background/60">
          {stage.steps.map((step) => (
            <div key={step.id} className="px-3 py-2 space-y-1">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex items-center gap-1.5 min-w-0">
                  <span className="font-medium text-foreground truncate">
                    {stepLabel(step, i18n)}
                  </span>
                  {step.removes_local && (
                    <span
                      className="inline-flex items-center text-destructive"
                      title={i18n._(msg`Removes or moves local files`)}
                      aria-label={i18n._(msg`Removes or moves local files`)}
                    >
                      <Trash2 className="h-3 w-3" />
                    </span>
                  )}
                  {step.uncertain && (
                    <span
                      className="inline-flex items-center text-muted-foreground"
                      title={i18n._(msg`Custom command output is uncertain`)}
                      aria-label={i18n._(
                        msg`Custom command output is uncertain`,
                      )}
                    >
                      <HelpCircle className="h-3 w-3" />
                    </span>
                  )}
                </div>

                <div className="flex items-center gap-2 shrink-0 text-[11px]">
                  <span
                    className={cn(
                      'inline-flex items-center gap-1 font-medium',
                      step.run_count > 0
                        ? 'text-emerald-600 dark:text-emerald-400'
                        : 'text-muted-foreground',
                    )}
                  >
                    {step.run_count > 0 && <CheckCircle2 className="h-3 w-3" />}
                    <Trans>{step.run_count} run</Trans>
                  </span>
                  {step.skip_count > 0 && (
                    <span className="text-muted-foreground">
                      <Trans>{step.skip_count} skipped</Trans>
                    </span>
                  )}
                </div>
              </div>

              {step.destination && (
                <div className="flex items-center gap-1 text-[11px] text-muted-foreground font-mono break-all">
                  <ArrowRight className="h-3 w-3 shrink-0 text-primary/70" />
                  <span>{step.destination}</span>
                </div>
              )}

              {step.skips.length > 0 && (
                <ul className="space-y-0.5 text-[11px] text-muted-foreground">
                  {step.skips.map((skip) => (
                    <li
                      key={`${skip.reason}:${skip.detail ?? ''}`}
                      className="flex items-baseline gap-1.5"
                    >
                      <span className="font-mono text-[10px] text-foreground/70">
                        {skip.count}×
                      </span>
                      <span>
                        {skipReasonText(i18n, skip.reason, skip.detail)}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
