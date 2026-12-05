import { useEffect, useId, useState, type ReactNode } from 'react';
import type { UseFormReturn } from 'react-hook-form';
import { useFormState, useWatch } from 'react-hook-form';
import { Link } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  ArrowLeft,
  ChevronDown,
  CopyPlus,
  Pencil,
  RotateCcw,
  Sparkles,
  Wand2,
} from 'lucide-react';
import type { JobPreset } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Disclosure, DisclosureContent } from '@/components/ui/disclosure';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { cn } from '@/lib/utils';
import {
  getStepBadgeColor,
  getStepIcon,
  PROCESSOR_META,
  resolveProcessorType,
} from '../../constants';
import { getPresetIoFlow, summarizePresetConfig } from '../../preset-summary';
import {
  IoFlowChip,
  StepUsageBadge,
  formatUsageCounts,
} from '../../step-usage';
import {
  getCategoryName,
  getJobPresetDescription,
  getJobPresetName,
  isDefaultPreset,
} from '../default-presets-i18n';
import {
  getProcessorDefaultConfig,
  getProcessorDefinition,
} from '../processors/registry';
import type { PresetFormValues } from '../preset-editor';
import { PresetMetaFields } from './preset-meta-fields';

// Quick H.264 transcode recipe layered onto remux schema defaults.
const H264_TRANSCODE = {
  video_codec: 'h264',
  audio_codec: 'aac',
  resolution: '1920x1080',
  crf: 23,
  preset: 'medium',
} as const;

interface PresetHeroProps {
  form: UseFormReturn<PresetFormValues>;
  initialData?: JobPreset | null;
  title: ReactNode;
  onDuplicate?: () => void;
  isDuplicating?: boolean;
}

/**
 * Full-width preset identity header with live configuration summary, usage
 * links, reset/duplicate actions, and a collapsible metadata drawer.
 */
export function PresetHero({
  form,
  initialData,
  title,
  onDuplicate,
  isDuplicating = false,
}: PresetHeroProps) {
  const { i18n } = useLingui();
  const detailsContentId = useId();
  const isCreate = !initialData;
  const [metaOpen, setMetaOpen] = useState(isCreate);
  const [pendingConfig, setPendingConfig] = useState<Record<
    string,
    unknown
  > | null>(null);

  const currentProcessor = useWatch({
    control: form.control,
    name: 'processor',
  });
  const watchedName = useWatch({ control: form.control, name: 'name' });
  const watchedCategory = useWatch({ control: form.control, name: 'category' });
  const watchedDescription = useWatch({
    control: form.control,
    name: 'description',
  });
  const watchedConfig = useWatch({
    control: form.control,
    name: 'config',
  }) as Record<string, unknown> | undefined;

  const { errors, submitCount } = useFormState({ control: form.control });
  const hasMetaError = Boolean(
    errors.id ||
    errors.name ||
    errors.category ||
    errors.description ||
    errors.processor,
  );

  // Open the metadata drawer automatically when a metadata field fails
  // validation, including on repeated submit attempts if the user collapsed it.
  useEffect(() => {
    if (hasMetaError) {
      setMetaOpen(true);
    }
  }, [hasMetaError, submitCount]);

  const isBuiltIn = Boolean(initialData && isDefaultPreset(initialData.id));
  const users = initialData?.used_by;
  const hasUsers = Boolean(users && users.length > 0);
  const usageSummary = hasUsers && users ? formatUsageCounts(i18n, users) : '';

  const processorType = resolveProcessorType(currentProcessor);
  const actionLabel = processorType
    ? i18n._(PROCESSOR_META[processorType].label)
    : currentProcessor;
  const Icon = getStepIcon(currentProcessor);
  const iconTone = getStepBadgeColor(
    currentProcessor,
    watchedCategory || undefined,
  );

  const displayName = initialData
    ? watchedName && watchedName !== initialData.name
      ? watchedName
      : getJobPresetName(initialData, i18n)
    : title;
  const displayDescription = initialData
    ? isBuiltIn
      ? getJobPresetDescription(initialData, i18n)
      : watchedDescription || ''
    : watchedDescription || '';

  const ioFlow = getPresetIoFlow(i18n, currentProcessor, watchedConfig);
  const configSummary = summarizePresetConfig(
    i18n,
    currentProcessor,
    watchedConfig,
  );

  const defaults = getProcessorDefaultConfig(
    getProcessorDefinition(currentProcessor),
  );
  const configDirty = form.getFieldState('config', form.formState).isDirty;

  const applyConfig = (config: Record<string, unknown>) => {
    form.setValue('config', config, { shouldDirty: true });
  };
  const requestConfig = (config: Record<string, unknown>) => {
    if (configDirty) setPendingConfig(config);
    else applyConfig(config);
  };

  return (
    <>
      <div className={cn(cardSurfaceVariants(), 'overflow-hidden')}>
        <div className="bg-gradient-to-br from-primary/[0.06] via-transparent to-transparent px-4 py-4 sm:px-6">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="flex min-w-0 flex-1 items-start gap-3">
              <Button
                variant="ghost"
                size="icon"
                className="-ml-1.5 mt-0.5 size-8 shrink-0 rounded-full text-muted-foreground hover:text-foreground"
                asChild
              >
                <Link to="/pipeline/presets">
                  <ArrowLeft className="size-4" />
                  <span className="sr-only">
                    <Trans>Back to presets</Trans>
                  </span>
                </Link>
              </Button>

              <div
                className={cn(
                  'flex size-10 shrink-0 items-center justify-center rounded-xl border shadow-2xs',
                  iconTone,
                )}
              >
                <Icon className="size-5" />
              </div>

              <div className="min-w-0 flex-1 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <h1 className="truncate text-base font-semibold tracking-tight text-foreground sm:text-lg">
                    {displayName}
                  </h1>
                  {isBuiltIn && (
                    <Badge
                      variant="secondary"
                      className="gap-1 bg-primary/10 text-[11px] font-medium text-primary hover:bg-primary/10"
                    >
                      <Sparkles className="size-3" />
                      <Trans>Built-in</Trans>
                    </Badge>
                  )}
                  <Badge variant="outline" className="text-[11px] font-normal">
                    {actionLabel}
                  </Badge>
                </div>
                {displayDescription && (
                  <p className="text-xs leading-relaxed text-muted-foreground line-clamp-2">
                    {displayDescription}
                  </p>
                )}
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2 shrink-0">
              {!isCreate && (
                <Button
                  type="button"
                  variant={metaOpen ? 'secondary' : 'outline'}
                  size="sm"
                  aria-expanded={metaOpen}
                  aria-controls={detailsContentId}
                  aria-invalid={hasMetaError || undefined}
                  onClick={() => setMetaOpen((open) => !open)}
                  className={cn(
                    'h-8 gap-1.5 text-xs',
                    hasMetaError &&
                      'border-destructive/60 text-destructive hover:text-destructive',
                  )}
                >
                  <Pencil className="size-3.5" />
                  <Trans context="preset header">Details</Trans>
                  <ChevronDown
                    className={cn(
                      'size-3.5 text-muted-foreground transition-transform duration-200',
                      metaOpen && 'rotate-180',
                    )}
                  />
                </Button>
              )}

              {defaults && currentProcessor === 'remux' && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() =>
                    requestConfig({ ...defaults, ...H264_TRANSCODE })
                  }
                  className="h-8 gap-1.5 text-xs"
                >
                  <Wand2 className="size-3.5" />
                  <Trans>H.264</Trans>
                </Button>
              )}

              {defaults && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => requestConfig(defaults)}
                  className="h-8 gap-1.5 text-xs"
                >
                  <RotateCcw className="size-3.5" />
                  <Trans>Reset to defaults</Trans>
                </Button>
              )}

              {isBuiltIn && onDuplicate && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={onDuplicate}
                  disabled={isDuplicating}
                  className="h-8 gap-1.5 text-xs"
                >
                  <CopyPlus className="size-3.5" />
                  <Trans>Duplicate to customise</Trans>
                </Button>
              )}
            </div>
          </div>

          <div className="mt-3.5 flex flex-wrap items-center justify-between gap-2 border-t border-dashed border-border/60 pt-3">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <IoFlowChip flow={ioFlow} />
              {configSummary && (
                <span
                  title={configSummary}
                  className="inline-flex max-w-full items-center gap-1.5 truncate rounded-full border border-primary/20 bg-primary/[0.06] px-2.5 py-0.5 text-xs text-foreground/90"
                >
                  <span
                    className="size-1.5 shrink-0 rounded-full bg-primary"
                    aria-hidden="true"
                  />
                  <span className="truncate">{configSummary}</span>
                </span>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <StepUsageBadge users={users} />
              {watchedCategory && (
                <Badge
                  variant="secondary"
                  className="text-[11px] font-normal text-muted-foreground"
                >
                  {getCategoryName(watchedCategory, i18n)}
                </Badge>
              )}
              {initialData && (
                <span
                  title={initialData.id}
                  className="hidden sm:inline-block max-w-[200px] truncate rounded-md bg-muted/60 px-2 py-0.5 font-mono text-[11px] text-muted-foreground"
                >
                  #{initialData.id}
                </span>
              )}
            </div>
          </div>
        </div>

        {(isBuiltIn || hasUsers) && (
          <div className="border-t border-border/50 bg-muted/25 px-4 py-2 text-xs text-muted-foreground sm:px-6">
            {isBuiltIn && hasUsers ? (
              <Trans>
                Built-in preset affecting {usageSummary}. Duplicate it to
                customise your own copy without affecting those pipelines.
              </Trans>
            ) : isBuiltIn ? (
              <Trans>
                This is a built-in preset. Duplicate it to create your own
                variant while keeping the default settings intact.
              </Trans>
            ) : (
              <Trans>
                Saving changes here applies to {usageSummary} referencing this
                preset.
              </Trans>
            )}
          </div>
        )}

        <Disclosure open={isCreate || metaOpen} onOpenChange={setMetaOpen}>
          <DisclosureContent
            id={detailsContentId}
            className="border-t border-border/50 bg-muted/20 px-4 py-4 sm:px-6"
          >
            <PresetMetaFields form={form} initialData={initialData} />
          </DisclosureContent>
        </Disclosure>
      </div>

      <AlertDialog
        open={pendingConfig !== null}
        onOpenChange={(open) => {
          if (!open) setPendingConfig(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              <Trans>Replace configuration?</Trans>
            </AlertDialogTitle>
            <AlertDialogDescription>
              <Trans>Your changes to this configuration will be lost.</Trans>
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>
              <Trans>Cancel</Trans>
            </AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (pendingConfig) applyConfig(pendingConfig);
              }}
            >
              <Trans>Replace</Trans>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
