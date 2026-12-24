import { useMemo, useState } from 'react';
import {
  AlertTriangle,
  BookmarkPlus,
  Check,
  Clock,
  Cloud,
  Combine,
  Film,
  FolderOutput,
  HardDrive,
  Image as ImageIcon,
  Layers,
  MessageSquare,
  Music,
  Sparkles,
  Trash2,
} from 'lucide-react';
import { Plural, Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  STAGES,
  type JobPreset,
  type PipelineRecipe,
  type Stage,
} from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';
import { computePipelineOutcome } from '@/components/pipeline/pipeline-outcome';
import { PipelineOutcomeBar } from '@/components/pipeline/pipeline-outcome-bar';
import { getPipelineStepDisplayName } from '@/components/pipeline/preset-summary';
import { STAGE_LABELS } from '@/components/pipeline/stage-fit';
import {
  buildWizardPlan,
  DEFAULT_WIZARD_ANSWERS,
  type StageStepsMap,
  type WizardAnswers,
  type WizardChatChoice,
  type WizardFormatChoice,
  type WizardStorageChoice,
} from './recipe-plan';
import { SaveAsRecipeDialog } from './save-as-recipe-dialog';

const STAGE_ICON: Record<Stage, typeof Layers> = {
  segment: Layers,
  paired: Combine,
  session: Clock,
};

interface ChoiceOption<T extends string> {
  value: T;
  title: ReturnType<typeof msg>;
  description: ReturnType<typeof msg>;
  disabled?: boolean;
}

function ChoiceCard({
  selected,
  disabled,
  onClick,
  title,
  description,
  kind = 'radio',
}: {
  selected: boolean;
  disabled?: boolean;
  onClick: () => void;
  title: string;
  description: string;
  kind?: 'radio' | 'checkbox';
}) {
  return (
    <button
      type="button"
      role={kind}
      aria-checked={selected}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        'text-left rounded-xl border px-3 py-2 transition-all flex items-start gap-2.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
        disabled && 'opacity-50 cursor-not-allowed',
        selected
          ? 'border-primary bg-primary/[0.06] ring-1 ring-primary/25'
          : 'border-border/60 bg-card-surface hover:border-primary/40',
      )}
    >
      <span
        className={cn(
          'mt-0.5 h-4 w-4 shrink-0 border flex items-center justify-center transition-colors',
          kind === 'radio' ? 'rounded-full' : 'rounded',
          selected
            ? 'border-primary bg-primary text-primary-foreground'
            : 'border-muted-foreground/40 bg-background',
        )}
      >
        {selected && <Check className="h-2.5 w-2.5" />}
      </span>
      <span className="min-w-0 space-y-0.5">
        <span className="block text-xs font-semibold text-foreground leading-snug">
          {title}
        </span>
        <span className="block text-[11px] text-muted-foreground leading-snug">
          {description}
        </span>
      </span>
    </button>
  );
}

export interface SetupWizardPanelProps {
  presets: readonly JobPreset[];
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  canEnableDanmu?: boolean;
  onApply: (plan: {
    stages: StageStepsMap;
    enableDanmu: boolean;
    savedRecipe?: PipelineRecipe;
  }) => void;
}

/**
 * Interactive "Choose what happens" wizard: pick-one cards for video format,
 * chat handling, and destination plus toggles for extras and cleanup, paired
 * with a live three-stage plan and outcome preview.
 */
export function SetupWizardPanel({
  presets,
  recordDanmuOn,
  danmuUnsupported = false,
  canEnableDanmu = false,
  onApply,
}: SetupWizardPanelProps) {
  const { i18n } = useLingui();
  const [answers, setAnswers] = useState<WizardAnswers>(DEFAULT_WIZARD_ANSWERS);
  const [saveDialogOpen, setSaveDialogOpen] = useState(false);

  const plan = useMemo(
    () => buildWizardPlan(answers, presets),
    [answers, presets],
  );

  // Reflect the user's explicit chat choice in the wizard preview so selecting
  // "No chat processing" visibly differs from "Keep chat (.xml)".
  const effectiveDanmuForPreview = danmuUnsupported
    ? false
    : answers.chat !== 'ignore';

  const outcome = useMemo(
    () =>
      computePipelineOutcome({
        stages: plan.stages,
        recordDanmuOn: effectiveDanmuForPreview,
        danmuUnsupported,
        presets,
      }),
    [danmuUnsupported, effectiveDanmuForPreview, plan.stages, presets],
  );

  const formatOptions: ChoiceOption<WizardFormatChoice>[] = [
    {
      value: 'keep',
      title: msg`Keep original`,
      description: msg`Leave recordings in their original format (FLV / TS)`,
    },
    {
      value: 'mp4',
      title: msg`MP4 (fast)`,
      description: msg`Re-wrap into MP4 with no quality loss`,
    },
    {
      value: 'h265',
      title: msg`Smaller H.265`,
      description: msg`Re-encode for smaller files (uses more CPU)`,
    },
    {
      value: 'merge_mp4',
      title: msg`One merged MP4`,
      description: msg`Join all parts into one MP4 when the stream ends`,
    },
  ];

  const chatOptions: ChoiceOption<WizardChatChoice>[] = [
    {
      value: 'ignore',
      title: msg`No chat processing`,
      description: msg`Do not process chat files`,
    },
    {
      value: 'keep_xml',
      title: msg`Keep chat (.xml)`,
      description: msg`Record and keep the raw chat file alongside video`,
      disabled: danmuUnsupported,
    },
    {
      value: 'ass',
      title: msg`Subtitles (.ass)`,
      description: msg`Convert chat into playable ASS subtitle files`,
      disabled: danmuUnsupported,
    },
    {
      value: 'burn_in',
      title: msg`Burn chat into video`,
      description: msg`Render scrolling chat directly onto each video part`,
      disabled: danmuUnsupported,
    },
  ];

  const storageOptions: ChoiceOption<WizardStorageChoice>[] = [
    {
      value: 'local',
      title: msg`Keep on this disk`,
      description: msg`Leave finished files in your output folder`,
    },
    {
      value: 'rclone',
      title: msg`Cloud (rclone)`,
      description: msg`Upload finished files to an rclone remote`,
    },
    {
      value: 'rship',
      title: msg`Cloud (Rship)`,
      description: msg`Upload finished files via Rship`,
    },
    {
      value: 'baidupcs',
      title: msg`Baidu Netdisk`,
      description: msg`Upload finished files via BaiduPCS-Go`,
    },
    {
      value: 'aliyunpan',
      title: msg`Aliyun Drive`,
      description: msg`Upload finished files via aliyunpan`,
    },
    {
      value: 'clouddrive2',
      title: msg`CloudDrive2`,
      description: msg`Upload finished files to a drive mounted in CloudDrive2`,
    },
    {
      value: 'folder',
      title: msg`Another folder`,
      description: msg`Copy or move finished files to another directory`,
    },
  ];

  const hasTransform =
    answers.format !== 'keep' ||
    answers.chat === 'ass' ||
    answers.chat === 'burn_in';
  const hasRemoteOrFolder = answers.storage !== 'local';
  // An empty destination is not yet a mistake, so the hint stays muted then.
  const destinationError =
    plan.destinationInvalid && answers.storageDestination.trim() !== '';
  const willTurnOnDanmu =
    !danmuUnsupported &&
    plan.requiresDanmu &&
    recordDanmuOn === false &&
    canEnableDanmu;

  return (
    <div className="grid grid-cols-1 lg:grid-cols-[minmax(0,1.45fr)_minmax(0,1fr)] gap-5 items-start">
      {/* Left: Visual choice groups */}
      <div className="space-y-3.5">
        {/* 1. Video format */}
        <section className="space-y-1.5">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
            <Film className="h-3.5 w-3.5 text-primary" />
            <Trans>1. Video format</Trans>
          </div>
          <div
            role="radiogroup"
            aria-label={i18n._(msg`Video format`)}
            className="grid grid-cols-1 sm:grid-cols-2 gap-2"
          >
            {formatOptions.map((option) => (
              <ChoiceCard
                key={option.value}
                selected={answers.format === option.value}
                onClick={() =>
                  setAnswers((prev) => ({ ...prev, format: option.value }))
                }
                title={i18n._(option.title)}
                description={i18n._(option.description)}
              />
            ))}
          </div>
        </section>

        {/* 2. Chat */}
        <section className="space-y-1.5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
              <MessageSquare className="h-3.5 w-3.5 text-primary" />
              <Trans>2. Chat (Danmu)</Trans>
            </div>
            {danmuUnsupported && (
              <span className="text-[11px] text-muted-foreground">
                <Trans>Not supported on this platform</Trans>
              </span>
            )}
          </div>
          <div
            role="radiogroup"
            aria-label={i18n._(msg`Chat (Danmu)`)}
            className="grid grid-cols-1 sm:grid-cols-2 gap-2"
          >
            {chatOptions.map((option) => (
              <ChoiceCard
                key={option.value}
                selected={answers.chat === option.value}
                disabled={option.disabled}
                onClick={() =>
                  setAnswers((prev) => ({ ...prev, chat: option.value }))
                }
                title={i18n._(option.title)}
                description={i18n._(option.description)}
              />
            ))}
          </div>
        </section>

        {/* 3. Extras */}
        <section className="space-y-1.5">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
            <Sparkles className="h-3.5 w-3.5 text-primary" />
            <Trans>3. Extras (optional)</Trans>
          </div>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
            <ChoiceCard
              kind="checkbox"
              selected={answers.thumbnail}
              onClick={() =>
                setAnswers((prev) => ({ ...prev, thumbnail: !prev.thumbnail }))
              }
              title={i18n._(msg`Preview thumbnail`)}
              description={i18n._(
                msg`Save a JPG thumbnail image for each video`,
              )}
            />
            <ChoiceCard
              kind="checkbox"
              selected={answers.audioMp3}
              onClick={() =>
                setAnswers((prev) => ({ ...prev, audioMp3: !prev.audioMp3 }))
              }
              title={i18n._(msg`Extract MP3 audio`)}
              description={i18n._(
                msg`Create a standalone MP3 audio file alongside video`,
              )}
            />
          </div>
        </section>

        {/* 4. Where to keep it */}
        <section className="space-y-1.5">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
            {answers.storage === 'local' ? (
              <HardDrive className="h-3.5 w-3.5 text-primary" />
            ) : answers.storage === 'folder' ? (
              <FolderOutput className="h-3.5 w-3.5 text-primary" />
            ) : (
              <Cloud className="h-3.5 w-3.5 text-primary" />
            )}
            <Trans>4. Where to keep it</Trans>
          </div>
          <div
            role="radiogroup"
            aria-label={i18n._(msg`Where to keep it`)}
            className="grid grid-cols-1 sm:grid-cols-2 gap-2"
          >
            {storageOptions.map((option) => (
              <ChoiceCard
                key={option.value}
                selected={answers.storage === option.value}
                onClick={() =>
                  setAnswers((prev) => ({
                    ...prev,
                    storage: option.value,
                    deleteAfterUpload:
                      option.value === 'local' ? false : prev.deleteAfterUpload,
                  }))
                }
                title={i18n._(option.title)}
                description={i18n._(option.description)}
              />
            ))}
          </div>

          {hasRemoteOrFolder && (
            <div className="space-y-1.5 pt-1">
              <Label htmlFor="wizard-destination" className="text-xs">
                {answers.storage === 'folder' ? (
                  <Trans>Destination folder (optional)</Trans>
                ) : answers.storage === 'clouddrive2' ? (
                  <Trans>Destination folder</Trans>
                ) : (
                  <Trans>Remote destination root (optional)</Trans>
                )}
              </Label>
              <Input
                id="wizard-destination"
                aria-required={answers.storage === 'clouddrive2' || undefined}
                aria-invalid={destinationError || undefined}
                aria-describedby={
                  plan.destinationInvalid
                    ? 'wizard-destination-hint'
                    : undefined
                }
                value={answers.storageDestination}
                onChange={(event) =>
                  setAnswers((prev) => ({
                    ...prev,
                    storageDestination: event.target.value,
                  }))
                }
                placeholder={
                  answers.storage === 'folder'
                    ? '/archive/recordings'
                    : answers.storage === 'baidupcs' ||
                        answers.storage === 'aliyunpan'
                      ? '/recordings'
                      : answers.storage === 'clouddrive2'
                        ? '/115/Recordings'
                        : 'gdrive:/recordings'
                }
                className="h-8 text-xs font-mono"
              />
              {plan.destinationInvalid && (
                <p
                  id="wizard-destination-hint"
                  className={cn(
                    'text-[11px]',
                    destinationError
                      ? 'text-destructive'
                      : 'text-muted-foreground',
                  )}
                >
                  {answers.storage === 'clouddrive2' ? (
                    <Trans>
                      Start with / and the name of a drive in CloudDrive2, such
                      as /115/Recordings
                    </Trans>
                  ) : (
                    <Trans>
                      Enter a destination, because the built-in upload preset
                      has none
                    </Trans>
                  )}
                </p>
              )}
            </div>
          )}
        </section>

        {/* 5. Clean up */}
        {(hasTransform || hasRemoteOrFolder) && (
          <section className="space-y-1.5">
            <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
              <Trash2 className="h-3.5 w-3.5 text-destructive" />
              <Trans>5. Clean up local files</Trans>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              {hasTransform && (
                <ChoiceCard
                  kind="checkbox"
                  selected={answers.deleteOriginals}
                  onClick={() =>
                    setAnswers((prev) => ({
                      ...prev,
                      deleteOriginals: !prev.deleteOriginals,
                    }))
                  }
                  title={i18n._(msg`Delete originals after converting`)}
                  description={i18n._(
                    msg`Free disk space once the new file succeeds`,
                  )}
                />
              )}
              {hasRemoteOrFolder && (
                <ChoiceCard
                  kind="checkbox"
                  selected={answers.deleteAfterUpload}
                  onClick={() =>
                    setAnswers((prev) => ({
                      ...prev,
                      deleteAfterUpload: !prev.deleteAfterUpload,
                    }))
                  }
                  title={
                    answers.storage === 'folder'
                      ? i18n._(msg`Move instead of copy`)
                      : i18n._(msg`Delete local copy after upload`)
                  }
                  description={
                    answers.storage === 'folder'
                      ? i18n._(msg`Remove files from the recording folder`)
                      : i18n._(msg`Free local disk after cloud upload finishes`)
                  }
                />
              )}
            </div>
          </section>
        )}
      </div>

      {/* Right: Live plan & outcome */}
      <aside className="rounded-2xl border border-border/60 bg-muted/20 p-4 space-y-4 lg:sticky lg:top-0">
        <div className="space-y-1">
          <h4 className="text-sm font-semibold text-foreground">
            <Trans>Your plan</Trans>
          </h4>
          <p className="text-xs text-muted-foreground">
            <Trans>
              Steps are automatically placed in the right stages and ordered
              safely.
            </Trans>
          </p>
        </div>

        <div className="space-y-2">
          {STAGES.map((stage) => {
            const steps = plan.stages[stage];
            const Icon = STAGE_ICON[stage];
            return (
              <div
                key={stage}
                className="rounded-xl border border-border/50 bg-background/70 px-3 py-2 space-y-1.5"
              >
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="inline-flex items-center gap-1.5 font-medium text-foreground">
                    <Icon className="h-3.5 w-3.5 text-primary/80" />
                    {i18n._(STAGE_LABELS[stage])}
                  </span>
                  <span className="text-[11px] text-muted-foreground">
                    {steps.length === 0 ? (
                      <Trans>No actions</Trans>
                    ) : (
                      <Plural
                        value={steps.length}
                        one="# step"
                        other="# steps"
                      />
                    )}
                  </span>
                </div>
                {steps.length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    {steps.map((step) => (
                      <Badge
                        key={step.id}
                        variant="secondary"
                        className="text-[10px] font-normal gap-1"
                      >
                        {step.id === 'thumbnail' && (
                          <ImageIcon className="h-2.5 w-2.5" />
                        )}
                        {step.id === 'audio' && (
                          <Music className="h-2.5 w-2.5" />
                        )}
                        {getPipelineStepDisplayName(step.step, i18n, presets)}
                      </Badge>
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </div>

        {willTurnOnDanmu && (
          <div className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-800 dark:text-amber-200 flex items-start gap-2">
            <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
            <span>
              <Trans>
                Applying this plan will also turn on{' '}
                <strong>Record Danmu</strong> here so chat files are recorded.
              </Trans>
            </span>
          </div>
        )}

        <PipelineOutcomeBar outcome={outcome} />

        <div className="flex flex-col gap-2 pt-1">
          <Button
            type="button"
            disabled={
              (plan.isEmpty && !willTurnOnDanmu) || plan.destinationInvalid
            }
            onClick={() =>
              onApply({
                stages: plan.stages,
                enableDanmu: willTurnOnDanmu,
              })
            }
            className="w-full"
          >
            <Trans>Apply to this configuration</Trans>
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={plan.isEmpty || plan.destinationInvalid}
            onClick={() => setSaveDialogOpen(true)}
            className="w-full gap-1.5"
          >
            <BookmarkPlus className="h-3.5 w-3.5" />
            <Trans>Save as reusable recipe</Trans>
          </Button>
        </div>
      </aside>

      <SaveAsRecipeDialog
        open={saveDialogOpen}
        onOpenChange={setSaveDialogOpen}
        stages={plan.stages}
        requiresDanmu={plan.requiresDanmu}
        onSaved={(savedRecipe) => {
          onApply({
            stages: plan.stages,
            enableDanmu: willTurnOnDanmu,
            savedRecipe,
          });
        }}
      />
    </div>
  );
}
