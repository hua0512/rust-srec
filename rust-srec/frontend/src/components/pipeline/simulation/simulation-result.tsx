import type { ReactNode } from 'react';
import { msg } from '@lingui/core/macro';
import { Plural, Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  AlertTriangle,
  ArrowRight,
  Ban,
  CheckCircle2,
  ChevronDown,
  CloudUpload,
  HardDrive,
  HelpCircle,
  MessageSquareOff,
  Trash2,
  TriangleAlert,
  XCircle,
} from 'lucide-react';
import type {
  FileBucket,
  PipelinePreviewResponse,
  PreviewStage,
  PreviewStageDisabledReason,
  PreviewStep,
  PreviewStepRef,
  PreviewTracedFile,
} from '@/api/schemas';
import { RemovedBadge } from '@/components/pipeline/pipeline-outcome-bar';
import { skipReasonText } from '@/components/pipeline/skip-reasons';
import { STAGE_LABELS, STAGE_TITLES } from '@/components/pipeline/stage-fit';
import { STAGE_VISUALS } from '@/components/pipeline/stage-visuals';
import {
  issueText,
  toolName,
} from '@/components/pipeline/workflows/issue-text';
import { Callout } from '@/components/shared/callout';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible';
import { formatBytes } from '@/lib/format';
import { cn } from '@/lib/utils';
import {
  bucketKey,
  destinationKey,
  destinationLabel,
  failureText,
  fileLabel,
  fileName,
  simulatedStepLabel,
} from './labels';

/** The file names shown of a list; the rest is counted. */
const SHOWN_FILES = 8;

type OnFail = (step: PreviewStepRef) => void;

/** The outcome of a simulation, then each stage with its steps, which open to show their files. */
export function SimulationResult({
  result,
  onFail,
}: {
  result: PipelinePreviewResponse;
  /** Offers to simulate the failure of a step; left out while one is simulated. */
  onFail?: OnFail;
}) {
  const { i18n } = useLingui();
  const missingTools = result.missing_tools.map(toolName).join(', ');
  const failsAsSetUp = result.stages.some((stage) =>
    stage.issues.some(
      ({ code }) => code === 'setting_missing' || code === 'settings_invalid',
    ),
  );
  const failing = result.stages
    .flatMap((stage) => stage.steps)
    .filter(({ failure }) => failure && failure.reason !== 'assumed').length;

  return (
    <div className="space-y-4">
      {result.missing_tools.length > 0 && (
        <Callout
          tone="error"
          icon={AlertTriangle}
          title={<Trans>Missing tools on server</Trans>}
        >
          {result.missing_tools.length === 1 ? (
            <Trans>
              These steps need {missingTools}, which was not found on the
              server.
            </Trans>
          ) : (
            <Trans>
              These steps need {missingTools}, which were not found on the
              server.
            </Trans>
          )}
        </Callout>
      )}

      {failsAsSetUp && (
        <Callout
          tone="warning"
          icon={AlertTriangle}
          title={<Trans>Some steps cannot work yet</Trans>}
        >
          <Trans>
            They will fail until their settings are complete, as shown on their
            stage below. This is what happens once they are.
          </Trans>
        </Callout>
      )}

      {failing > 0 && (
        <Callout
          tone="warning"
          icon={AlertTriangle}
          title={
            <Plural
              value={failing}
              one="# step would fail"
              other="# steps would fail"
            />
          }
        >
          <Trans>The stages below show why, and what that stops.</Trans>
        </Callout>
      )}

      <section className="rounded-xl border border-border/60 bg-muted/20 p-3.5 space-y-3">
        <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
          <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
            <Trans>Simulated outcome</Trans>
          </h4>
          <p className="flex flex-wrap gap-x-3 text-xs text-muted-foreground">
            <span>
              <Plural
                value={result.segment_count}
                one="# video part"
                other="# video parts"
              />
            </span>
            <span>
              <Plural
                value={result.chat_count}
                one="# chat file"
                other="# chat files"
              />
            </span>
            {result.total_size_bytes > 0 && (
              <span className="font-mono text-[11px]">
                {formatBytes(result.total_size_bytes)}
              </span>
            )}
          </p>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
          <OutcomeCard
            icon={<HardDrive className="h-3.5 w-3.5 text-emerald-500" />}
            title={<Trans>Kept locally</Trans>}
            emptyText={<Trans>Nothing kept locally</Trans>}
          >
            {result.kept_local.map((bucket) => (
              <Badge
                key={bucketKey(bucket)}
                variant="secondary"
                className="text-[11px] font-normal"
              >
                <CountedLabel bucket={bucket} />
              </Badge>
            ))}
          </OutcomeCard>

          <OutcomeCard
            icon={<CloudUpload className="h-3.5 w-3.5 text-blue-500" />}
            title={<Trans>Uploaded / Copied</Trans>}
            emptyText={<Trans>No uploads or copies</Trans>}
          >
            {result.uploaded.map((destination) => (
              <p
                key={destinationKey(destination)}
                className="w-full text-[11px] leading-snug break-all"
              >
                <span className="font-mono font-medium">
                  {destination.count} ×
                </span>{' '}
                <span className="text-muted-foreground">
                  {destinationLabel(i18n, destination)}
                </span>
              </p>
            ))}
          </OutcomeCard>

          <OutcomeCard
            icon={<Trash2 className="h-3.5 w-3.5 text-destructive" />}
            title={<Trans>Removed locally</Trans>}
            emptyText={<Trans>Nothing removed</Trans>}
          >
            {result.removed_local.map((bucket) => (
              <RemovedBadge key={bucketKey(bucket)} bucket={bucket}>
                <CountedLabel bucket={bucket} />
              </RemovedBadge>
            ))}
          </OutcomeCard>
        </div>

        {result.has_uncertain_steps && (
          <p className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
            <HelpCircle className="h-3.5 w-3.5 shrink-0" />
            <Trans>
              Custom command steps are simulated as pass-through because their
              outputs cannot be predicted without running them.
            </Trans>
          </p>
        )}
      </section>

      {result.stages.map((stage, index) => (
        <StageResult
          key={stage.stage}
          stage={stage}
          files={result.files}
          feedsLaterStage={result.stages
            .slice(index + 1)
            .some((later) => later.steps.length > 0 && !later.disabled_reason)}
          onFail={onFail}
        />
      ))}
    </div>
  );
}

function CountedLabel({ bucket }: { bucket: FileBucket }) {
  const { i18n } = useLingui();
  return (
    <>
      <span className="font-mono">{bucket.count} ×</span>{' '}
      {fileLabel(i18n, bucket)}
    </>
  );
}

function OutcomeCard({
  icon,
  title,
  emptyText,
  children,
}: {
  icon: ReactNode;
  title: ReactNode;
  emptyText: ReactNode;
  children: readonly ReactNode[];
}) {
  return (
    <div className="rounded-lg border border-border/50 bg-background/70 p-2.5 space-y-1.5">
      <div className="flex items-center gap-1.5 font-medium text-foreground">
        {icon}
        {title}
      </div>
      {children.length > 0 ? (
        <div className="flex flex-wrap gap-1.5">{children}</div>
      ) : (
        <p className="text-[11px] text-muted-foreground">{emptyText}</p>
      )}
    </div>
  );
}

function DisabledReason({ reason }: { reason: PreviewStageDisabledReason }) {
  switch (reason) {
    case 'record_danmu_off':
      return (
        <Trans>
          Skipped because “Record chat” is off for this configuration.
        </Trans>
      );
    case 'platform_unsupported':
      return (
        <Trans>Skipped because this platform does not provide chat.</Trans>
      );
    case 'no_chat_files':
      return <Trans>Skipped because this stream recorded no chat files.</Trans>;
  }
}

function StageResult({
  stage,
  files,
  feedsLaterStage,
  onFail,
}: {
  stage: PreviewStage;
  files: readonly PreviewTracedFile[];
  feedsLaterStage: boolean;
  onFail?: OnFail;
}) {
  const { i18n } = useLingui();
  const meta = STAGE_VISUALS[stage.stage];
  const StageIcon = meta.icon;
  const issues = stage.issues.filter(
    (issue) => issue.code !== 'tool_not_found' && issue.severity === 'warning',
  );
  const labels = new Map(
    stage.steps.map((step) => [step.id, simulatedStepLabel(i18n, step)]),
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
          <DisabledReason reason={stage.disabled_reason} />
        </p>
      )}

      {stage.errors.length > 0 && (
        <div className="space-y-1 rounded-lg border border-destructive/30 bg-destructive/5 px-2.5 py-1.5 text-xs text-destructive">
          {stage.errors.map((error) => (
            <p key={error}>{error}</p>
          ))}
        </div>
      )}

      {issues.length > 0 && (
        <ul className="space-y-1 rounded-lg border border-amber-500/25 bg-amber-500/[0.07] px-2.5 py-1.5 text-[11px] text-amber-800 dark:text-amber-300">
          {issues.map((issue) => {
            const label = issue.step_id
              ? (labels.get(issue.step_id) ?? issue.step_id)
              : undefined;
            return (
              <li
                key={`${issue.code}:${issue.step_id ?? ''}:${issue.message}`}
                className="flex items-start gap-1.5"
              >
                <AlertTriangle className="h-3 w-3 shrink-0 mt-0.5 text-amber-600 dark:text-amber-400" />
                <span>
                  {label && (
                    <span
                      className="font-semibold text-amber-900 dark:text-amber-200 mr-1.5"
                      title={issue.step_id ?? undefined}
                    >
                      {label}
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
        <ul className="divide-y divide-border/40 rounded-lg border border-border/50 bg-background/60">
          {stage.steps.map((step) => (
            <StepResult
              key={step.id}
              step={step}
              label={labels.get(step.id) ?? step.id}
              receivedFrom={step.depends_on.map((id) => labels.get(id) ?? id)}
              files={files}
              onFail={
                onFail && step.run_count > 0 && !step.failure
                  ? () => onFail({ stage: stage.stage, step_id: step.id })
                  : undefined
              }
            />
          ))}
        </ul>
      )}

      {feedsLaterStage && stage.steps.length > 0 && !stage.disabled_reason && (
        <FileRow
          title={<Trans>Passed on to the next stage</Trans>}
          total={stage.handed_on.total}
          className="px-3"
        >
          {stage.handed_on.files.map((index) => (
            <FileChip key={index} file={files[index]} />
          ))}
        </FileRow>
      )}
    </section>
  );
}

function StepResult({
  step,
  label,
  receivedFrom,
  files,
  onFail,
}: {
  step: PreviewStep;
  label: string;
  /** The steps it takes its files from; empty when it starts with those of the stage. */
  receivedFrom: readonly string[];
  files: readonly PreviewTracedFile[];
  onFail?: () => void;
}) {
  const { i18n } = useLingui();
  const sources = receivedFrom.join(', ');
  const { received, written, handed_on, removed, skipped } = step.files;
  const failure = step.failure && failureText(i18n, step.failure);

  return (
    <li>
      <Collapsible>
        <CollapsibleTrigger className="group flex w-full flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2 text-left text-xs outline-none hover:bg-muted/40 focus-visible:ring-[3px] focus-visible:ring-ring/50">
          <span className="flex min-w-0 items-center gap-1.5">
            <ChevronDown
              className="h-3.5 w-3.5 shrink-0 -rotate-90 text-muted-foreground transition-transform group-data-[state=open]:rotate-0"
              aria-hidden
            />
            <span
              className={cn(
                'truncate font-medium text-foreground',
                step.stopped &&
                  step.run_count === 0 &&
                  'text-muted-foreground line-through',
              )}
              title={step.id}
            >
              {label}
            </span>
            {step.removes_local && (
              <Trash2
                className="h-3 w-3 shrink-0 text-destructive"
                role="img"
                aria-label={i18n._(msg`Removes or moves local files`)}
              />
            )}
            {step.uncertain && (
              <HelpCircle
                className="h-3 w-3 shrink-0 text-muted-foreground"
                role="img"
                aria-label={i18n._(msg`Custom command output is uncertain`)}
              />
            )}
          </span>
          <StepState step={step} />
        </CollapsibleTrigger>

        {failure && (
          <p className="px-3 pb-2 text-[11px] text-destructive break-words">
            {failure}
          </p>
        )}

        {step.destination && (
          <p className="flex items-center gap-1 px-3 pb-2 text-[11px] text-muted-foreground font-mono break-all">
            <ArrowRight className="h-3 w-3 shrink-0 text-primary/70" />
            <span>{step.destination}</span>
          </p>
        )}

        <CollapsibleContent className="space-y-2.5 border-t border-border/40 bg-muted/20 px-3 py-2.5">
          <FileRow
            title={
              sources ? (
                <Trans>Receives from {sources}</Trans>
              ) : (
                <Trans>Starts with</Trans>
              )
            }
            total={received.total}
          >
            {received.files.map((index) => (
              <FileChip key={index} file={files[index]} />
            ))}
          </FileRow>
          {skipped.total > 0 && (
            <FileRow title={<Trans>Skips</Trans>} total={skipped.total} stacked>
              {skipped.files.map(({ file, reason, detail }) => (
                <FileChip
                  key={file}
                  file={files[file]}
                  note={skipReasonText(i18n, reason, detail)}
                />
              ))}
            </FileRow>
          )}
          {(written.total > 0 || step.outputs_unknown) && (
            <FileRow title={<Trans>Makes</Trans>} total={written.total}>
              {step.outputs_unknown
                ? [
                    <span
                      key="unknown"
                      className="text-[11px] text-muted-foreground"
                    >
                      <Trans>Files that cannot be known in advance</Trans>
                    </span>,
                  ]
                : written.files.map((index) => (
                    <FileChip key={index} file={files[index]} />
                  ))}
            </FileRow>
          )}
          {removed.total > 0 && (
            <FileRow title={<Trans>Removes</Trans>} total={removed.total}>
              {removed.files.map((index) => (
                <FileChip key={index} file={files[index]} removed />
              ))}
            </FileRow>
          )}
          <FileRow title={<Trans>Passes on</Trans>} total={handed_on.total}>
            {handed_on.files.map((index) => (
              <FileChip key={index} file={files[index]} />
            ))}
          </FileRow>

          {onFail && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="h-7 gap-1.5 px-2.5 text-xs"
              onClick={onFail}
            >
              <TriangleAlert className="h-3.5 w-3.5" />
              <Trans>What if this step fails?</Trans>
            </Button>
          )}
        </CollapsibleContent>
      </Collapsible>
    </li>
  );
}

/**
 * How a step fares over the runs of its stage. One that a failure stops can still have run for the
 * files of the other runs, such as those of chat files.
 */
function StepState({ step }: { step: PreviewStep }) {
  return (
    <span className="flex shrink-0 items-center gap-2 text-[11px]">
      {step.failure && (
        <Badge
          variant="outline"
          className="gap-1 text-[10px] font-medium border-destructive/30 bg-destructive/5 text-destructive"
        >
          <XCircle className="h-3 w-3" />
          <Trans>Fails</Trans>
        </Badge>
      )}
      {step.stopped && (
        <Badge
          variant="outline"
          className="gap-1 text-[10px] font-medium border-amber-500/30 bg-amber-500/5 text-amber-700 dark:text-amber-300"
        >
          <Ban className="h-3 w-3" />
          <Trans>Stopped</Trans>
        </Badge>
      )}
      {(step.run_count > 0 || !(step.failure || step.stopped)) && (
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
      )}
      {step.skip_count > 0 && (
        <span className="text-muted-foreground">
          <Trans>{step.skip_count} skipped</Trans>
        </span>
      )}
    </span>
  );
}

/** A titled list of files, cut to the first ones; `total` counts those the response left out too. */
function FileRow({
  title,
  total,
  stacked = false,
  className,
  children,
}: {
  title: ReactNode;
  total: number;
  /** One file per line, for a list that says something about each. */
  stacked?: boolean;
  className?: string;
  children: readonly ReactNode[];
}) {
  const shown = children.slice(0, SHOWN_FILES);
  const more = total - shown.length;
  return (
    <div
      className={cn(
        'grid gap-x-3 gap-y-1 sm:grid-cols-[9rem_minmax(0,1fr)]',
        className,
      )}
    >
      <p className="text-[11px] font-medium leading-5 text-muted-foreground">
        {title}
      </p>
      <div
        className={cn(
          'flex min-w-0 flex-wrap items-center gap-1.5',
          stacked && 'flex-col items-start',
        )}
      >
        {shown.length > 0 ? (
          shown
        ) : (
          <span className="text-[11px] text-muted-foreground">
            <Trans>Nothing</Trans>
          </span>
        )}
        {more > 0 && (
          <span className="text-[11px] text-muted-foreground">
            <Plural value={more} one="and # more" other="and # more" />
          </span>
        )}
      </div>
    </div>
  );
}

function FileChip({
  file,
  note,
  removed = false,
}: {
  file: PreviewTracedFile;
  note?: string;
  removed?: boolean;
}) {
  const { i18n } = useLingui();
  return (
    <span className="inline-flex max-w-full flex-wrap items-center gap-x-1.5">
      <span
        className={cn(
          'rounded-md border border-border/60 bg-background px-1.5 py-0.5 font-mono text-[11px] break-all',
          removed && 'text-muted-foreground line-through',
          removed &&
            !file.copied_to &&
            'border-destructive/30 bg-destructive/5 text-destructive',
        )}
      >
        {fileName(i18n, file)}
        {file.elsewhere && !removed && (
          <span className="font-sans text-muted-foreground">
            {' '}
            · <Trans>other folder</Trans>
          </span>
        )}
      </span>
      {note && (
        <span className="text-[11px] text-muted-foreground">{note}</span>
      )}
    </span>
  );
}
