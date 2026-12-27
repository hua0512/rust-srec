import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Form } from '@/components/ui/form';
import { cn } from '@/lib/utils';
import { ScrollArea } from '@/components/ui/scroll-area';
import { zodResolver } from '@hookform/resolvers/zod';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  Loader2,
  Unlink,
  AlertTriangle,
  Info,
  BookmarkPlus,
} from 'lucide-react';
import { useMemo, useState, memo, Suspense, type ReactNode } from 'react';
import { useForm } from 'react-hook-form';
import { toast } from 'sonner';
import { z } from 'zod';
import type { DagStepDefinition, PipelineStep, Stage } from '@/api/schemas';
import { summarizePresetConfig } from '@/components/pipeline/preset-summary';
import { useProcessorContracts } from '@/components/pipeline/stage-fit';
import {
  SaveAsPresetDialog,
  type SaveAsPresetDraft,
} from './save-as-preset-dialog';
import {
  getProcessorDefinition,
  getProcessorFormValues,
} from '@/components/pipeline/presets/processors/registry';
import {
  buildPresetProcessorMap,
  getTransformDependencyIds,
  hasUnresolvedDeleteRisk,
} from './delete-warning';
import { usePresetByName, useReferencedPresets } from './preset-lookup';
import { PresetLookupStatus } from './preset-lookup-status';
import { getStepIdError, getStepName, runsAfter } from './step-operations';
import { Checkbox } from '@/components/ui/checkbox';
import { DialogForm } from '@/components/shared/dialog-form';
import { Input as UiInput } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Switch } from '@/components/ui/switch';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog';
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

/**
 * Turns the retry and timeout inputs into the optional step fields: attempts
 * of 1 or less (or blank) mean no retry policy, a blank timeout means the
 * worker pool default, and a blank backoff leaves the backend default.
 */
function stepPolicyFromInputs(
  attempts: string,
  backoffSecs: string,
  timeoutSecs: string,
): Pick<DagStepDefinition, 'retry' | 'timeout_secs'> {
  const positiveInt = (value: string): number | undefined => {
    const parsed = Number.parseInt(value.trim(), 10);
    return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
  };
  const policy: Pick<DagStepDefinition, 'retry' | 'timeout_secs'> = {};
  const maxAttempts = positiveInt(attempts);
  if (maxAttempts !== undefined && maxAttempts > 1) {
    const backoff = Number.parseInt(backoffSecs.trim(), 10);
    policy.retry = {
      max_attempts: maxAttempts,
      ...(Number.isFinite(backoff) && backoff >= 0
        ? { backoff_secs: backoff }
        : {}),
    };
  }
  const timeout = positiveInt(timeoutSecs);
  if (timeout !== undefined) {
    policy.timeout_secs = timeout;
  }
  return policy;
}

const PROCESSOR_FORM_FALLBACK = (
  <div className="flex items-center justify-center py-8">
    <Loader2 className="h-6 w-6 animate-spin text-muted-foreground" />
  </div>
);

function StepSwitch({
  id,
  label,
  description,
  ...switchProps
}: {
  id: string;
  label: ReactNode;
  description: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onCheckedChange: (checked: boolean) => void;
}) {
  return (
    <div className="flex items-start justify-between gap-4 rounded-lg border border-border/40 bg-background/50 p-3">
      <div className="min-w-0 space-y-1">
        <Label htmlFor={id} className="text-sm font-medium">
          {label}
        </Label>
        <p id={`${id}-description`} className="text-xs text-muted-foreground">
          {description}
        </p>
      </div>
      <Switch id={id} aria-describedby={`${id}-description`} {...switchProps} />
    </div>
  );
}

interface StepConfigDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  dagStep: DagStepDefinition | null;
  onSave: (dagStep: DagStepDefinition) => void;
  allSteps?: DagStepDefinition[];
  currentStepIndex?: number;
  /** The stage the step runs at; nothing follows the last one. */
  stage?: Stage;
}

/** A stored step or preset config, which older records keep as a JSON string. */
function parseConfig(config: unknown): Record<string, unknown> {
  if (!config) return {};
  if (typeof config === 'string') {
    try {
      return JSON.parse(config);
    } catch (e) {
      console.error('Failed to parse config:', e);
      return {};
    }
  }
  return config as Record<string, unknown>;
}

/** What the edit form starts from: an inline step's config over its processor's defaults. */
function initialFormValues(step: PipelineStep | null): Record<string, unknown> {
  if (step?.type !== 'inline') return {};
  return getProcessorFormValues(
    getProcessorDefinition(step.processor),
    parseConfig(step.config),
  );
}

export const StepConfigDialog = memo(function StepConfigDialog(
  props: StepConfigDialogProps,
) {
  const { open, onOpenChange, dagStep } = props;
  // Each opening, and each step object handed in while open, is a fresh editing session: the
  // body remounts and seeds its state from `dagStep` on its first render. Closing keeps the
  // session, so the body does not remount during the exit animation.
  const [session, setSession] = useState({ open, dagStep, id: 0 });
  if (session.open !== open || session.dagStep !== dagStep) {
    const opened = open && (!session.open || session.dagStep !== dagStep);
    setSession({ open, dagStep, id: opened ? session.id + 1 : session.id });
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-6xl! p-0 h-[90vh] flex flex-col gap-0 bg-card/95 backdrop-blur-xl border-border/50 shadow-2xl rounded-2xl overflow-hidden">
        <StepConfigDialogBody key={session.id} {...props} />
      </DialogContent>
    </Dialog>
  );
});

type PendingSave =
  | { kind: 'inline'; data: Record<string, unknown> }
  | { kind: 'link'; presetName: string };

function StepConfigDialogBody({
  open,
  onOpenChange,
  dagStep,
  onSave,
  allSteps = [],
  currentStepIndex = -1,
  stage,
}: StepConfigDialogProps) {
  const { i18n } = useLingui();
  const step = dagStep?.step || null;
  // 0. Handle Step Types
  const isPreset = step?.type === 'preset';
  const presetName = isPreset ? step.name : null;
  const isWorkflow = step?.type === 'workflow';
  const workflowName = isWorkflow ? step.name : null;
  // Processor of the preset at the moment handleDetach ran. `isDetached` is derived from it, so
  // once the user is editing a detached copy the form and commitStep no longer depend on
  // `presetDetail` — a refetch that stops resolving the preset cannot swap the processor or turn
  // the save into a no-op.
  const [detachedProcessor, setDetachedProcessor] = useState<string | null>(
    null,
  );
  const isDetached = detachedProcessor !== null;
  const activeInlineProcessor = isPreset
    ? detachedProcessor
    : step?.type === 'inline'
      ? step.processor
      : null;
  // Non-null while the delete-after-transform confirmation dialog is open, so "Add anyway"
  // completes the deferred inline save or preset link and closing always clears it.
  const [pendingSave, setPendingSave] = useState<PendingSave | null>(null);
  const [savePresetDraft, setSavePresetDraft] =
    useState<SaveAsPresetDraft | null>(null);

  // The preset this step names. `presetDetail.processor` picks the form shown in the read-only
  // preview and the inline step that handleDetach/performSave write back, so it must be the
  // preset the DAG runner would resolve — null unless a preset carries exactly `presetName`.
  const {
    preset: presetDetail,
    isLoading: isLoadingPreset,
    isError: isPresetError,
  } = usePresetByName(presetName, isPreset && open);

  // 1. Determine processor definition
  const processorDef = useMemo(() => {
    if (!step) return null;

    // If it's a preset, we only have a processor definition if we've detached it locally
    if (isPreset) {
      return detachedProcessor
        ? getProcessorDefinition(detachedProcessor)
        : null;
    }

    // For inline steps, use the processor directly
    if (step.type === 'inline') {
      return getProcessorDefinition(step.processor);
    }

    return null;
  }, [step, isPreset, detachedProcessor]);

  // 2. Create form schema (dynamically)
  const formSchema = useMemo(() => {
    return processorDef?.schema || z.any();
  }, [processorDef]);

  // 3. Seed the form from the step; detaching resets it to the preset's config.
  const [defaultValues] = useState(() => initialFormValues(step));
  const form = useForm({
    resolver: zodResolver(formSchema),
    defaultValues,
  });

  const commitStep = (finalStepContent: PipelineStep) => {
    if (!dagStep || idError) return;
    onSave({
      id: idValue,
      depends_on: dependsOn,
      step: finalStepContent,
      ...stepPolicyFromInputs(retryAttempts, retryBackoff, timeoutSecs),
      ...(continueOnFailure ? { continue_on_failure: true } : {}),
      ...(passesToNextStage ? { pass_to_next_stage: true } : {}),
    });
    onOpenChange(false);
  };

  const executePendingSave = (pending: PendingSave) => {
    if (pending.kind === 'link') {
      commitStep({ type: 'preset', name: pending.presetName });
      return;
    }

    let finalStepContent: PipelineStep;
    if (isPreset && detachedProcessor) {
      finalStepContent = {
        type: 'inline',
        processor: detachedProcessor,
        config: pending.data,
      };
    } else if (step?.type === 'inline') {
      finalStepContent = {
        ...step,
        config: pending.data,
      };
    } else {
      finalStepContent = step!;
    }
    commitStep(finalStepContent);
  };

  const commitOrConfirm = (pending: PendingSave) => {
    if (!dagStep || idError) return;
    // Block saving a delete step wired after a transform until the user confirms. The dialog
    // alert and canvas badge explain why; "Add anyway" in the confirmation runs executePendingSave.
    if (transformDependencyIds.length > 0 || unresolvedDeleteRisk) {
      setPendingSave(pending);
      return;
    }
    executePendingSave(pending);
  };

  const handleSubmit = (data: Record<string, unknown>) => {
    commitOrConfirm({ kind: 'inline', data });
  };

  const handleInvalidSubmit = () => {
    toast.error(i18n._(msg`Fix configuration errors before saving`));
  };

  // Determine processor definition for the preset (for display purposes)
  const presetProcessorDef = useMemo(() => {
    if (!presetDetail) return null;
    return getProcessorDefinition(presetDetail.processor);
  }, [presetDetail]);

  const presetConfig = presetDetail?.config;
  const presetValues = useMemo(
    () => getProcessorFormValues(presetProcessorDef, parseConfig(presetConfig)),
    [presetProcessorDef, presetConfig],
  );

  // Form for displaying the preset config (read-only)
  const presetForm = useForm({ values: presetValues, disabled: true });

  const [idValue, setIdValue] = useState(dagStep?.id || '');
  const [dependsOn, setDependsOn] = useState<string[]>(
    dagStep?.depends_on || [],
  );
  const [retryAttempts, setRetryAttempts] = useState(
    dagStep?.retry ? String(dagStep.retry.max_attempts) : '',
  );
  const [retryBackoff, setRetryBackoff] = useState(
    dagStep?.retry?.backoff_secs != null
      ? String(dagStep.retry.backoff_secs)
      : '',
  );
  const [timeoutSecs, setTimeoutSecs] = useState(
    dagStep?.timeout_secs != null ? String(dagStep.timeout_secs) : '',
  );
  const [continueOnFailure, setContinueOnFailure] = useState(
    dagStep?.continue_on_failure === true,
  );
  const [passesToNextStage, setPassesToNextStage] = useState(
    dagStep?.pass_to_next_stage === true,
  );
  const isLastStep = !allSteps.some(
    (other, index) =>
      index !== currentStepIndex &&
      dagStep !== null &&
      other.depends_on?.includes(dagStep.id),
  );
  const idError = getStepIdError(allSteps, currentStepIndex, idValue);

  // Warn when this delete step depends on a transform step: the DAG feeds it that step's
  // produced (converted) file, so deleting would discard the result rather than the source.
  // Uses the live `dependsOn` state so the warning tracks edits made in this dialog.
  const warningStep = useMemo(
    () =>
      dagStep
        ? {
            ...dagStep,
            depends_on: dependsOn,
            step: detachedProcessor
              ? {
                  type: 'inline' as const,
                  processor: detachedProcessor,
                  config: {},
                }
              : dagStep.step,
          }
        : null,
    [dagStep, dependsOn, detachedProcessor],
  );
  const lookupSteps = useMemo(
    () =>
      warningStep
        ? [
            ...allSteps.filter((_, index) => index !== currentStepIndex),
            warningStep,
          ]
        : allSteps,
    [warningStep, allSteps, currentStepIndex],
  );
  const lookup = useReferencedPresets(lookupSteps, open);
  const contracts = useProcessorContracts(open);
  const presetProcessorByName = useMemo(
    () => buildPresetProcessorMap(lookup.presets),
    [lookup.presets],
  );
  const transformDependencyIds = useMemo(
    () =>
      warningStep
        ? getTransformDependencyIds(
            warningStep,
            allSteps,
            presetProcessorByName,
            contracts,
          )
        : [],
    [warningStep, allSteps, presetProcessorByName, contracts],
  );
  const unresolvedDeleteRisk = warningStep
    ? hasUnresolvedDeleteRisk(
        warningStep,
        allSteps,
        presetProcessorByName,
        contracts,
      )
    : false;

  const transformDepLabel = transformDependencyIds.join(', ');

  const handleDetach = () => {
    if (!presetDetail) return;

    // Copy the preset's stored config, not the preview form's state, into the edit form.
    form.reset(presetValues);

    // Switch to "Edit" mode locally
    setDetachedProcessor(presetDetail.processor);
  };

  const handleOpenSaveAsPreset = (data: Record<string, unknown>) => {
    if (!activeInlineProcessor) return;
    setSavePresetDraft({
      processor: activeInlineProcessor,
      config: data,
      defaultName: idValue.trim() || activeInlineProcessor,
      defaultDescription:
        summarizePresetConfig(i18n, activeInlineProcessor, data) ?? '',
    });
  };

  return (
    <>
      {/* Custom Header */}
      <DialogHeader className="p-6 pr-12 pb-4 border-b border-border/40 shrink-0 space-y-1">
        <DialogTitle className="text-lg font-semibold tracking-tight">
          {isWorkflow ? (
            <Trans>Workflow Step</Trans>
          ) : isPreset && !isDetached ? (
            <Trans>Preset Step</Trans>
          ) : (
            <span className="flex items-center gap-2 text-left">
              <span className="text-muted-foreground font-normal">
                <Trans>Configure</Trans>
              </span>
              <span>
                {(processorDef && i18n._(processorDef.label)) ||
                  (step?.type === 'inline'
                    ? step.processor
                    : detachedProcessor)}
              </span>
            </span>
          )}
        </DialogTitle>
        <DialogDescription className="text-sm text-muted-foreground">
          {isWorkflow ? (
            <Trans>
              This step is a sub-workflow:{' '}
              <strong className="text-foreground">{workflowName}</strong>.
            </Trans>
          ) : isPreset && !isDetached ? (
            <Trans>
              This step is linked to the preset{' '}
              <strong className="text-foreground">{presetName}</strong>.
            </Trans>
          ) : (
            <Trans>Modify the parameters for this processing step.</Trans>
          )}
        </DialogDescription>
      </DialogHeader>

      {/* Surfaced above the tabs (not only in Flow & Dependencies) so a delete-after-transform
            misconfiguration is visible the moment the step is opened, regardless of active tab. */}
      {transformDependencyIds.length > 0 && (
        <div className="px-6 pt-4 shrink-0">
          <Alert variant="destructive" className="bg-destructive/5">
            <AlertTriangle className="h-4 w-4" />
            <AlertDescription>
              <Trans>
                This Delete step will delete the files produced by{' '}
                <strong className="text-foreground">{transformDepLabel}</strong>{' '}
                (the converted result), not your original recording. To delete
                the original source after converting, enable "Remove Input on
                Success" on the transcode step instead.
              </Trans>
            </AlertDescription>
          </Alert>
        </div>
      )}

      {/* Content Body */}
      <Tabs
        defaultValue={isWorkflow ? 'flow' : 'config'}
        className="flex-1 min-h-0 flex flex-col overflow-hidden"
      >
        <div className="px-6 pt-6 pb-2 shrink-0">
          <TabsList className="w-full justify-start h-auto p-1 bg-muted/50 rounded-full gap-1">
            {!isWorkflow && (
              <TabsTrigger
                value="config"
                className="rounded-full px-4 py-2 flex-1 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow-sm transition-all"
              >
                <Trans>Step Configuration</Trans>
              </TabsTrigger>
            )}
            <TabsTrigger
              value="flow"
              className="rounded-full px-4 py-2 flex-1 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow-sm transition-all"
            >
              <Trans>Flow & Dependencies</Trans>
            </TabsTrigger>
          </TabsList>
        </div>

        {/* TAB 1: CONFIGURATION */}
        <TabsContent
          value="config"
          className="flex-1 min-h-0 mt-0 flex flex-col data-[state=inactive]:hidden"
        >
          <ScrollArea className="flex-1 min-h-0 bg-background/50" type="always">
            {isPreset && !isDetached ? (
              // PRESET VIEW
              <div className="p-6">
                {isLoadingPreset && (
                  <div className="flex items-center justify-center p-8 text-muted-foreground">
                    <Loader2 className="h-6 w-6 animate-spin mr-2" />
                    <Trans>Loading preset details...</Trans>
                  </div>
                )}
                {presetDetail && (
                  <div className="space-y-6 [&_input:not([data-preview-interactive])]:pointer-events-none [&_textarea]:pointer-events-none [&_label]:pointer-events-none [&_button:not([role=tab]):not([data-preview-interactive])]:pointer-events-none [&_input:not([data-preview-interactive])]:opacity-70 [&_textarea]:opacity-70 [&_label]:opacity-70 [&_button:not([role=tab]):not([data-preview-interactive])]:opacity-70 grayscale-[0.1]">
                    <div className="flex items-center gap-2 mb-4">
                      <div className="h-8 w-1 rounded bg-primary/20" />
                      <h3 className="font-semibold text-lg tracking-tight">
                        {presetProcessorDef && i18n._(presetProcessorDef.label)}{' '}
                        <Trans>Configuration</Trans>
                      </h3>
                    </div>
                    <div className={cn(cardSurfaceVariants(), 'p-6')}>
                      <Form {...presetForm}>
                        <DialogForm
                          className="contents"
                          // Read-only preview: its fields can still be reached with Tab, and
                          // Enter in a lone text field would submit it.
                          onSubmit={(event) => event.preventDefault()}
                        >
                          {presetProcessorDef && (
                            <Suspense fallback={PROCESSOR_FORM_FALLBACK}>
                              <presetProcessorDef.component
                                control={presetForm.control}
                              />
                            </Suspense>
                          )}
                        </DialogForm>
                      </Form>
                    </div>
                  </div>
                )}
                {!isLoadingPreset && !presetDetail && isPresetError && (
                  <Alert variant="destructive" className="bg-destructive/5">
                    <AlertTriangle className="h-4 w-4" />
                    <AlertDescription>
                      <Trans>
                        Could not load the preset{' '}
                        <strong className="text-foreground">
                          {presetName}
                        </strong>
                        . Check that the server is reachable and try again.
                      </Trans>
                    </AlertDescription>
                  </Alert>
                )}
                {/* A step naming no existing preset still runs: resolve_dag_step falls back to
                      treating the name as a processor, so this states what happens rather than
                      reporting a broken step. */}
                {!isLoadingPreset && !presetDetail && !isPresetError && (
                  <Alert>
                    <Info className="h-4 w-4" />
                    <AlertDescription>
                      <Trans>
                        No preset named{' '}
                        <strong className="text-foreground">
                          {presetName}
                        </strong>{' '}
                        is defined. If an action goes by that name, this step
                        runs it with its default settings; otherwise the
                        post-processing fails to start. Point the step at an
                        existing preset to see and edit its settings here.
                      </Trans>
                    </AlertDescription>
                  </Alert>
                )}
              </div>
            ) : (
              // EDIT VIEW
              <div className="p-6">
                {processorDef ? (
                  <Form {...form}>
                    <DialogForm
                      onSubmit={form.handleSubmit(
                        handleSubmit,
                        handleInvalidSubmit,
                      )}
                      className="contents"
                    >
                      <Suspense fallback={PROCESSOR_FORM_FALLBACK}>
                        <processorDef.component control={form.control} />
                      </Suspense>
                    </DialogForm>
                  </Form>
                ) : (
                  <div className="flex items-center justify-center text-muted-foreground p-6">
                    <Trans>
                      No configuration form available for this action.
                    </Trans>
                  </div>
                )}
              </div>
            )}
          </ScrollArea>
        </TabsContent>

        {/* TAB 2: FLOW & DEPENDENCIES */}
        <TabsContent
          value="flow"
          className="flex-1 min-h-0 mt-0 flex flex-col data-[state=inactive]:hidden"
        >
          <ScrollArea className="flex-1 min-h-0 bg-background/50" type="always">
            <div className="p-6 max-w-2xl mx-auto space-y-6">
              <div className="flex items-center gap-2 mb-6">
                <div className="h-8 w-1 rounded bg-blue-500/50" />
                <div className="text-left">
                  <h3 className="font-semibold text-lg tracking-tight">
                    <Trans>DAG Configuration</Trans>
                  </h3>
                  <p className="text-sm text-muted-foreground">
                    <Trans>
                      Define how this step identifies itself and connects to
                      others.
                    </Trans>
                  </p>
                </div>
              </div>

              <div className="space-y-6">
                <div className="space-y-3">
                  <Label htmlFor="step-id" className="text-sm font-medium">
                    <Trans>Step Identifier (Unique)</Trans>
                  </Label>
                  <div className="relative">
                    <div className="absolute inset-y-0 left-0 pl-3 flex items-center pointer-events-none">
                      <span className="text-muted-foreground text-xs font-mono">
                        #
                      </span>
                    </div>
                    <UiInput
                      id="step-id"
                      aria-invalid={!!idError}
                      aria-describedby={idError ? 'step-id-error' : undefined}
                      value={idValue}
                      onChange={(e) => setIdValue(e.target.value)}
                      placeholder={i18n._(msg`e.g., process-video`)}
                      className="pl-7 bg-background/50 font-mono text-sm"
                    />
                  </div>
                  {idError && (
                    <p
                      id="step-id-error"
                      role="alert"
                      className="text-sm text-destructive"
                    >
                      {idError === 'empty' ? (
                        <Trans>Step ID is required.</Trans>
                      ) : idError === 'reserved' ? (
                        <Trans>This step ID is reserved.</Trans>
                      ) : (
                        <Trans>Step ID must be unique.</Trans>
                      )}
                    </p>
                  )}
                  <p className="text-[10px] text-muted-foreground">
                    <Trans>
                      A unique ID used by other steps to reference this one.
                    </Trans>
                  </p>
                </div>

                <div className="space-y-3">
                  <Label className="text-sm font-medium">
                    <Trans>Depends On (Ancestors)</Trans>
                  </Label>
                  <div className="border border-border/40 rounded-lg bg-background/50 overflow-hidden">
                    <div className="p-1 max-h-[300px] overflow-y-auto">
                      {allSteps.length > 1 ? (
                        <div className="space-y-1 p-2">
                          {allSteps
                            .filter((_, idx) => idx !== currentStepIndex) // Cannot depend on self
                            .map((otherStep) => {
                              const otherId = otherStep.id;
                              const isDep = dependsOn.includes(otherId);
                              // The two would wait for each other. A link that already does so
                              // can still be taken off.
                              const isBlocked =
                                !isDep &&
                                dagStep !== null &&
                                runsAfter(allSteps, otherId, dagStep.id);

                              return (
                                <div
                                  key={otherId}
                                  className={`flex items-center space-x-3 p-3 rounded-md transition-colors ${
                                    isDep
                                      ? 'bg-primary/10 border border-primary/20'
                                      : 'hover:bg-muted/50 border border-transparent'
                                  }`}
                                >
                                  <Checkbox
                                    id={`dep-${otherId}`}
                                    checked={isDep}
                                    disabled={isBlocked}
                                    onCheckedChange={(checked) => {
                                      if (checked) {
                                        setDependsOn([...dependsOn, otherId]);
                                      } else {
                                        setDependsOn(
                                          dependsOn.filter(
                                            (d) => d !== otherId,
                                          ),
                                        );
                                      }
                                    }}
                                  />
                                  <label
                                    htmlFor={`dep-${otherId}`}
                                    className={cn(
                                      'flex-1 flex items-center justify-between',
                                      isBlocked
                                        ? 'cursor-not-allowed'
                                        : 'cursor-pointer',
                                    )}
                                  >
                                    <span className="font-mono text-xs font-semibold">
                                      {otherId}
                                      {isBlocked && (
                                        <span className="ml-2 font-sans font-normal text-muted-foreground">
                                          <Trans>Runs after this step</Trans>
                                        </span>
                                      )}
                                    </span>
                                    <span className="text-xs text-muted-foreground bg-muted px-2 py-0.5 rounded-full">
                                      {getStepName(otherStep.step)}
                                    </span>
                                  </label>
                                </div>
                              );
                            })}
                        </div>
                      ) : (
                        <div className="p-8 text-center text-muted-foreground text-sm italic">
                          <Trans>No other steps available to depend on.</Trans>
                        </div>
                      )}
                    </div>
                  </div>
                  <p className="text-[10px] text-muted-foreground">
                    <Trans>
                      Select the steps that must complete successfully before
                      this step runs.
                    </Trans>
                  </p>
                </div>

                {stage !== 'session' && (
                  <StepSwitch
                    id="step-pass-to-next-stage"
                    label={<Trans>Also send files to the next stage</Trans>}
                    description={
                      isLastStep ? (
                        <Trans>
                          No step runs after this one, so its files already go
                          to the next stage.
                        </Trans>
                      ) : (
                        <Trans>
                          The next stage only gets the files of the last steps.
                          Turn this on if it also needs the files of this step.
                        </Trans>
                      )
                    }
                    checked={isLastStep || passesToNextStage}
                    disabled={isLastStep}
                    onCheckedChange={setPassesToNextStage}
                  />
                )}

                <StepSwitch
                  id="step-continue-on-failure"
                  label={<Trans>Continue if this step fails</Trans>}
                  description={
                    <Trans>
                      The next steps still run once all attempts are used up. If
                      this step changes files, they get the unchanged ones; a
                      thumbnail or an upload passes nothing on.
                    </Trans>
                  }
                  checked={continueOnFailure}
                  onCheckedChange={setContinueOnFailure}
                />

                <div className="space-y-3">
                  <Label className="text-sm font-medium">
                    <Trans>Retries and timeout</Trans>
                  </Label>
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <div className="space-y-1">
                      <Label
                        htmlFor="step-retry-attempts"
                        className="text-xs text-muted-foreground"
                      >
                        <Trans>Attempts (including the first run)</Trans>
                      </Label>
                      <UiInput
                        id="step-retry-attempts"
                        type="number"
                        min={1}
                        step={1}
                        value={retryAttempts}
                        onChange={(e) => setRetryAttempts(e.target.value)}
                        placeholder="1"
                        className="bg-background/50 font-mono text-sm"
                      />
                    </div>
                    <div className="space-y-1">
                      <Label
                        htmlFor="step-retry-backoff"
                        className="text-xs text-muted-foreground"
                      >
                        <Trans>Retry backoff (seconds)</Trans>
                      </Label>
                      <UiInput
                        id="step-retry-backoff"
                        type="number"
                        min={0}
                        step={1}
                        value={retryBackoff}
                        onChange={(e) => setRetryBackoff(e.target.value)}
                        placeholder="60"
                        className="bg-background/50 font-mono text-sm"
                      />
                    </div>
                    <div className="space-y-1">
                      <Label
                        htmlFor="step-timeout"
                        className="text-xs text-muted-foreground"
                      >
                        <Trans>Timeout (seconds)</Trans>
                      </Label>
                      <UiInput
                        id="step-timeout"
                        type="number"
                        min={1}
                        step={1}
                        value={timeoutSecs}
                        onChange={(e) => setTimeoutSecs(e.target.value)}
                        placeholder={i18n._(msg`pool default`)}
                        className="bg-background/50 font-mono text-sm"
                      />
                    </div>
                  </div>
                  <p className="text-[10px] text-muted-foreground">
                    <Trans>
                      Leave attempts empty or at 1 for no automatic retry; the
                      backoff doubles after each failed attempt and takes over
                      retries from upload processors. Failure notifications are
                      sent only once all attempts are spent or on a
                      non-retryable error. Leave the timeout empty to use the
                      worker pool default.
                    </Trans>
                  </p>
                </div>
              </div>
            </div>
          </ScrollArea>
        </TabsContent>
      </Tabs>

      <div className="px-6">
        <PresetLookupStatus {...lookup} />
      </div>
      {/* Footer Actions */}
      <div className="p-6 pt-4 border-t bg-background/50 backdrop-blur shrink-0 flex justify-between items-center z-10">
        <Button
          type="button"
          variant="ghost"
          onClick={() => onOpenChange(false)}
        >
          <Trans>Cancel</Trans>
        </Button>

        <div className="flex items-center gap-2">
          {isPreset && !isDetached && (
            <Button
              type="button"
              variant="outline"
              onClick={handleDetach}
              disabled={isLoadingPreset || !presetDetail}
              className="gap-2"
            >
              <Unlink className="h-4 w-4" />
              <Trans>Detach & Edit</Trans>
            </Button>
          )}
          {activeInlineProcessor && processorDef && (
            <Button
              type="button"
              variant="outline"
              disabled={!!idError}
              onClick={form.handleSubmit(
                handleOpenSaveAsPreset,
                handleInvalidSubmit,
              )}
              className="gap-2"
            >
              <BookmarkPlus className="h-4 w-4" />
              <Trans>Save as preset</Trans>
            </Button>
          )}
          <Button
            type="submit"
            disabled={!!idError}
            onClick={form.handleSubmit(handleSubmit, handleInvalidSubmit)}
          >
            <Trans>Save Changes</Trans>
          </Button>
        </div>
      </div>
      <SaveAsPresetDialog
        draft={savePresetDraft}
        onClose={() => setSavePresetDraft(null)}
        onSaved={(savedName, linkToStep) => {
          setSavePresetDraft(null);
          if (linkToStep) {
            commitOrConfirm({ kind: 'link', presetName: savedName });
          }
        }}
      />
      <AlertDialog
        open={pendingSave !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setPendingSave(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {unresolvedDeleteRisk ? (
                <Trans>Save with incomplete delete checks?</Trans>
              ) : (
                <Trans>Delete the converted result?</Trans>
              )}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {unresolvedDeleteRisk ? (
                <Trans>
                  Some of these steps could not be checked. This step may delete
                  a converted result. Save anyway?
                </Trans>
              ) : (
                <Trans>
                  This Delete step depends on{' '}
                  <strong className="text-foreground">
                    {transformDepLabel}
                  </strong>{' '}
                  and will delete the converted result, not your original
                  recording. To delete the original after converting, enable
                  "Remove Input on Success" on the transcode step. Add this
                  Delete step anyway?
                </Trans>
              )}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>
              <Trans>Cancel</Trans>
            </AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                const pending = pendingSave;
                setPendingSave(null);
                if (pending) executePendingSave(pending);
              }}
            >
              <Trans>Add anyway</Trans>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
