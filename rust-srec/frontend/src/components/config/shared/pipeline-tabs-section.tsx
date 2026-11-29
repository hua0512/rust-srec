import {
  ReactNode,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useWatch } from 'react-hook-form';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { AnimatePresence, motion } from 'motion/react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  Clock,
  Combine,
  Layers,
  MessageSquareOff,
  TriangleAlert,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Callout } from '@/components/shared/callout';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { StatusInfoTooltip } from '@/components/shared/status-info-tooltip';
import { genericLazy } from '@/lib/generic-component';
import { cn } from '@/lib/utils';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import type { PipelineStep, Stage } from '@/api/schemas';
import {
  StageActionsContext,
  type StageActions,
} from '@/components/pipeline/workflows/stage-actions-context';
import {
  appendStep,
  createStepId,
  getStepName,
} from '@/components/pipeline/workflows/step-operations';
import { STAGE_TITLES } from '@/components/pipeline/stage-fit';
import { DanmuUnsupportedAlert } from './danmu-unsupported-alert';
import {
  useEffectiveRecordDanmu,
  type RecordDanmuSource,
} from './use-effective-record-danmu';
import { setConfigValue } from './form-path';
import {
  planStepMove,
  readSlotSteps,
  slotInherits,
  undoStepMove,
  writeSlotSteps,
  type SlotStorage,
} from './pipeline-slot-value';

// The step editor pulls in the flow-graph library, which is far larger than the rest of a config
// page, so it only loads once the pipeline tab is opened.
const PipelineConfigAdapter = genericLazy<
  typeof import('./pipeline-config-adapter').PipelineConfigAdapter
>(() =>
  import('./pipeline-config-adapter').then((m) => ({
    default: m.PipelineConfigAdapter,
  })),
);

interface PipelineTabsSectionProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  /**
   * Field holding each pipeline. Omit `paired` or `session` for an entity that has no such
   * field; its tab then explains that the pipeline is unavailable.
   */
  names: {
    perSegment: Path<TFieldValues>;
    paired?: Path<TFieldValues>;
    session?: Path<TFieldValues>;
  };
  /**
   * Names stored inside each DAG definition. Supplied by the global settings page, whose
   * partial update also needs an empty DAG rather than `null` to clear a pipeline.
   */
  dagNames?: { perSegment?: string; paired?: string; session?: string };
  mode?: 'json' | 'object';
  /** The platform is known to have no danmu support, so the paired pipeline never runs. */
  danmuUnsupported?: boolean;
  /**
   * Where this config's Record Danmu value lives and what it inherits from. With it, a "Part +
   * chat ready" stage that has steps but will never run is dimmed and explained.
   */
  recordDanmu?: RecordDanmuSource<TFieldValues>;
  /** Stage to open at and scroll to, such as one a link asked for; the first stage otherwise. */
  initialStage?: Stage;
  /**
   * Called once `initialStage` has been shown. An owner whose tabs remount this section clears
   * `initialStage` here, so re-entering the tab neither resets the stage nor scrolls again.
   */
  onInitialStageShown?: () => void;
}

const STAGE_TABS = {
  segment: 'per-segment',
  paired: 'paired',
  session: 'session',
} as const satisfies Record<Stage, string>;
type StageTab = (typeof STAGE_TABS)[Stage];

const TRIGGER_CLASS =
  'flex-1 min-w-[100px] sm:min-w-0 gap-2 rounded-lg text-muted-foreground hover:bg-muted aria-selected:!bg-primary aria-selected:!text-primary-foreground aria-selected:!shadow-md aria-selected:font-medium transition-all';

const TOOLTIP_CLASS =
  'p-0 border-border/50 shadow-xl bg-background/95 backdrop-blur-md overflow-hidden';
const TOOLTIP_ARROW_CLASS = 'bg-background fill-background';

function EditorFallback() {
  return (
    <div className="flex items-center justify-center min-h-[500px] text-muted-foreground bg-background/20 backdrop-blur-sm border-white/5 rounded-lg border animate-pulse">
      <Trans>Loading editor components...</Trans>
    </div>
  );
}

/**
 * The three pipeline triggers over the step editor, shared by the global settings page and the
 * template / platform / streamer editors so both offer the same tabs and explanations.
 */
export function PipelineTabsSection<TFieldValues extends FieldValues>({
  form,
  names,
  dagNames,
  mode = 'object',
  danmuUnsupported,
  recordDanmu,
  initialStage,
  onInitialStageShown,
}: PipelineTabsSectionProps<TFieldValues>) {
  // Only the global settings page names its DAGs, and its update request treats a `null` field
  // as "leave unchanged", so emptying a pipeline there has to send an empty DAG. Override fields
  // clear to `null`, which is how they express "inherit".
  const emptyValue = dagNames ? 'dag' : 'null';
  const { i18n } = useLingui();
  const reducedMotion = usePrefersReducedMotion();
  const recordDanmuOn = useEffectiveRecordDanmu(form, recordDanmu);
  const pairedValue: unknown = useWatch({
    control: form.control,
    name: names.paired as Path<TFieldValues>,
    disabled: !names.paired,
  });
  const pairedHasSteps =
    names.paired !== undefined && readSlotSteps(pairedValue).length > 0;
  const recordDanmuOff = pairedHasSteps && recordDanmuOn === false;
  // Steps that wait for chat which never comes: the tab is dimmed until that changes.
  const pairedIdle = recordDanmuOff || (pairedHasSteps && !!danmuUnsupported);
  const [tab, setTab] = useState<StageTab>(
    STAGE_TABS[initialStage ?? 'segment'],
  );
  // A linked stage may sit below the fold, as on the global settings page. Only the stage this
  // section mounted with is scrolled to.
  const tabsRef = useRef<HTMLDivElement>(null);
  const mountStage = useRef(initialStage);
  const shownRef = useRef(onInitialStageShown);
  shownRef.current = onInitialStageShown;
  useEffect(() => {
    if (!mountStage.current) return;
    tabsRef.current?.scrollIntoView({ block: 'start' });
    shownRef.current?.();
  }, []);

  const fieldFor = useCallback(
    (stage: Stage) =>
      ({
        segment: names.perSegment,
        paired: names.paired,
        session: names.session,
      })[stage],
    [names.perSegment, names.paired, names.session],
  );
  const dagNameFor = useCallback(
    (stage: Stage) =>
      ({
        segment: dagNames?.perSegment,
        paired: dagNames?.paired,
        session: dagNames?.session,
      })[stage] ?? 'pipeline',
    [dagNames?.perSegment, dagNames?.paired, dagNames?.session],
  );

  // Watched so the Move there and Add there instead tooltips follow the target's current value.
  const segmentValue: unknown = useWatch({
    control: form.control,
    name: names.perSegment,
  });
  const sessionValue: unknown = useWatch({
    control: form.control,
    name: names.session as Path<TFieldValues>,
    disabled: !names.session,
  });

  const stageActions = useMemo<StageActions>(() => {
    const storage = (stage: Stage): SlotStorage => ({
      mode,
      dagName: dagNameFor(stage),
      emptyValue,
    });
    const inheritedNotice = (stage: Stage) => {
      const target = i18n._(STAGE_TITLES[stage]);
      return i18n._(
        msg`“${target}” now uses its own steps here instead of inheriting.`,
      );
    };
    const watched: Record<Stage, unknown> = {
      segment: segmentValue,
      paired: pairedValue,
      session: sessionValue,
    };
    return {
      canEdit: (stage) => fieldFor(stage) !== undefined,
      inherits: (stage) =>
        fieldFor(stage) !== undefined &&
        slotInherits(watched[stage], { emptyValue }),
      addStep: (stage: Stage, step: PipelineStep) => {
        const name = fieldFor(stage);
        if (!name) return;
        const previous: unknown = form.getValues(name);
        const current = readSlotSteps(previous);
        const next = appendStep(current, {
          id: createStepId(step, current),
          step,
          depends_on: [],
        });
        writeSlotSteps(form, name, next, storage(stage));
        setTab(STAGE_TABS[stage]);
        if (slotInherits(previous, { emptyValue })) {
          toast(inheritedNotice(stage), { duration: 8000 });
        }
      },
      moveStep: (from, stepId, to) => {
        const fromName = fieldFor(from);
        const toName = fieldFor(to);
        if (!fromName || !toName) return;
        const previous = {
          from: form.getValues(fromName) as unknown,
          to: form.getValues(toName) as unknown,
        };
        const moved = planStepMove(previous, stepId, {
          from: storage(from),
          to: storage(to),
        });
        if (!moved) return;

        const options = {
          shouldDirty: true,
          shouldTouch: true,
          shouldValidate: true,
        };
        setConfigValue(form, fromName, moved.from, options);
        setConfigValue(form, toName, moved.to, options);
        setTab(STAGE_TABS[to]);

        const step = readSlotSteps(previous.from).find(
          (candidate) => candidate.id === stepId,
        );
        const stepLabel = step ? getStepName(step.step) : stepId;
        const target = i18n._(STAGE_TITLES[to]);
        const runsThere = i18n._(
          msg`It runs there once you save, which can start work it never did before.`,
        );
        toast(i18n._(msg`Moved “${stepLabel}” to “${target}”`), {
          description: moved.replacesInherited
            ? `${inheritedNotice(to)} ${runsThere}`
            : runsThere,
          duration: 8000,
          action: {
            label: i18n._(msg`Undo`),
            onClick: () => {
              const restore = undoStepMove(
                {
                  from: form.getValues(fromName) as unknown,
                  to: form.getValues(toName) as unknown,
                },
                moved,
                previous,
              );
              if (!restore) {
                toast.error(
                  i18n._(
                    msg`Not undone: one of the stages was edited after the move.`,
                  ),
                );
                return;
              }
              setConfigValue(form, fromName, restore.from, options);
              setConfigValue(form, toName, restore.to, options);
              setTab(STAGE_TABS[from]);
            },
          },
        });
      },
    };
  }, [
    dagNameFor,
    emptyValue,
    fieldFor,
    form,
    i18n,
    mode,
    pairedValue,
    segmentValue,
    sessionValue,
  ]);

  return (
    <StageActionsContext.Provider value={stageActions}>
      <TooltipProvider>
        <Tabs
          ref={tabsRef}
          value={tab}
          onValueChange={(value) => setTab(value as StageTab)}
          className="w-full"
        >
          <TabsList className="flex flex-wrap sm:flex-nowrap sm:grid sm:grid-cols-3 mb-6 bg-muted/60 p-1 py-1 rounded-xl h-auto overflow-x-auto no-scrollbar">
            <Tooltip>
              <TooltipTrigger asChild>
                <TabsTrigger value="per-segment" className={TRIGGER_CLASS}>
                  <Layers className="w-4 h-4" />
                  <span className="hidden sm:inline">
                    <Trans>Every part</Trans>
                  </span>
                  <span className="sm:hidden text-xs">
                    <Trans context="post-processing stage">Part</Trans>
                  </span>
                </TabsTrigger>
              </TooltipTrigger>
              <TooltipContent
                className={TOOLTIP_CLASS}
                arrowClassName={TOOLTIP_ARROW_CLASS}
              >
                <StatusInfoTooltip
                  theme="blue"
                  icon={<Layers className="w-4 h-4" />}
                  title={<Trans>While recording · every part</Trans>}
                  subtitle={
                    <Trans>Runs for each finished video or chat file</Trans>
                  }
                >
                  <p className="text-xs text-muted-foreground leading-relaxed">
                    <Trans>
                      Runs as soon as a part of the recording finishes, once for
                      each finished video or chat file. Use it for work on a
                      single file, such as converting, thumbnails, or uploading
                      each part. Actions that only work on videos skip chat
                      files, and the other way round.
                    </Trans>
                  </p>
                </StatusInfoTooltip>
              </TooltipContent>
            </Tooltip>

            <Tooltip>
              <TooltipTrigger asChild>
                <TabsTrigger
                  value="paired"
                  className={cn(TRIGGER_CLASS, pairedIdle && 'opacity-60')}
                >
                  <Combine className="w-4 h-4" />
                  <span className="hidden sm:inline">
                    <Trans>Part + chat ready</Trans>
                  </span>
                  <span className="sm:hidden text-xs">
                    <Trans>Part + chat</Trans>
                  </span>
                  <AnimatePresence initial={false}>
                    {pairedIdle && (
                      <motion.span
                        key="idle"
                        initial={
                          reducedMotion ? false : { opacity: 0, scale: 0.6 }
                        }
                        animate={{ opacity: 1, scale: 1 }}
                        exit={
                          reducedMotion
                            ? { opacity: 0 }
                            : { opacity: 0, scale: 0.6 }
                        }
                        transition={{ duration: 0.2 }}
                        className="inline-flex"
                      >
                        <TriangleAlert className="h-3.5 w-3.5 text-amber-500" />
                      </motion.span>
                    )}
                  </AnimatePresence>
                </TabsTrigger>
              </TooltipTrigger>
              <TooltipContent
                className={TOOLTIP_CLASS}
                arrowClassName={TOOLTIP_ARROW_CLASS}
              >
                <StatusInfoTooltip
                  theme="orange"
                  icon={<Combine className="w-4 h-4" />}
                  title={<Trans>When a part's chat is ready</Trans>}
                  subtitle={
                    <Trans>
                      Runs when a part's video and its chat are ready
                    </Trans>
                  }
                >
                  <div className="space-y-2">
                    <p className="text-xs text-muted-foreground leading-relaxed">
                      <Trans>
                        Runs once both the video of a part and its chat file are
                        finished, so actions that need both, such as burning
                        chat into the video, can use them together.
                      </Trans>
                    </p>
                    <p className="text-xs font-medium text-orange-500/80">
                      <Trans>Requires "Record Danmu" to be enabled.</Trans>
                    </p>
                  </div>
                </StatusInfoTooltip>
              </TooltipContent>
            </Tooltip>

            <Tooltip>
              <TooltipTrigger asChild>
                <TabsTrigger value="session" className={TRIGGER_CLASS}>
                  <Clock className="w-4 h-4" />
                  <span className="hidden sm:inline">
                    <Trans>Stream ended</Trans>
                  </span>
                  <span className="sm:hidden text-xs">
                    <Trans context="post-processing stage">Ended</Trans>
                  </span>
                </TabsTrigger>
              </TooltipTrigger>
              <TooltipContent
                className={TOOLTIP_CLASS}
                arrowClassName={TOOLTIP_ARROW_CLASS}
              >
                <StatusInfoTooltip
                  theme="violet"
                  icon={<Clock className="w-4 h-4" />}
                  title={<Trans>When the stream ends</Trans>}
                  subtitle={<Trans>Runs once after the stream ends</Trans>}
                >
                  <p className="text-xs text-muted-foreground leading-relaxed">
                    <Trans>
                      Runs once after the stream ends and the post-processing of
                      every part has finished. Use it for work on the whole
                      stream, such as merging parts, a final upload,
                      notifications, or cleanup.
                    </Trans>
                  </p>
                </StatusInfoTooltip>
              </TooltipContent>
            </Tooltip>
          </TabsList>

          <TabsContent
            value="per-segment"
            className="focus-visible:outline-none"
          >
            <div className="space-y-4">
              <Alert className="bg-blue-500/5 border-blue-500/20 text-blue-600 dark:text-blue-400">
                <Layers className="h-4 w-4" />
                <AlertTitle>
                  <Trans>While recording · every part</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs">
                  <Trans>
                    Runs for each video or chat file as soon as it is finished.
                  </Trans>
                </AlertDescription>
              </Alert>
              <PipelineEditor
                form={form}
                name={names.perSegment}
                stage="segment"
                dagName={dagNames?.perSegment}
                mode={mode}
                emptyValue={emptyValue}
              />
            </div>
          </TabsContent>

          <TabsContent value="paired" className="focus-visible:outline-none">
            <div className="space-y-4">
              <Alert className="bg-orange-500/5 border-orange-500/20 text-orange-600 dark:text-orange-400">
                <Combine className="h-4 w-4" />
                <AlertTitle>
                  <Trans>When a part's chat is ready</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs space-y-1">
                  <p>
                    <Trans>
                      Runs when a part's video and its chat are ready.
                    </Trans>
                  </p>
                  <p className="font-semibold">
                    <Trans>Requires "Record Danmu" to be enabled.</Trans>
                  </p>
                </AlertDescription>
              </Alert>
              {danmuUnsupported && <DanmuUnsupportedAlert />}
              {recordDanmu && recordDanmuOff && !danmuUnsupported && (
                <Callout
                  tone="warning"
                  icon={MessageSquareOff}
                  title={<Trans>These steps will not run</Trans>}
                  action={
                    <Button
                      type="button"
                      size="sm"
                      className="mt-2"
                      onClick={() =>
                        setConfigValue(form, recordDanmu.field, true, {
                          shouldDirty: true,
                          shouldTouch: true,
                        })
                      }
                    >
                      <Trans>Turn on Record Danmu</Trans>
                    </Button>
                  }
                >
                  <Trans>
                    "Record Danmu" is off here, so no part ever has its chat
                    ready.
                  </Trans>
                </Callout>
              )}
              {names.paired ? (
                <PipelineEditor
                  form={form}
                  name={names.paired}
                  stage="paired"
                  dagName={dagNames?.paired}
                  mode={mode}
                  emptyValue={emptyValue}
                />
              ) : (
                <UnsupportedPipeline>
                  <Trans>
                    Post-processing when a part's chat is ready is not available
                    here.
                  </Trans>
                </UnsupportedPipeline>
              )}
            </div>
          </TabsContent>

          <TabsContent value="session" className="focus-visible:outline-none">
            <div className="space-y-4">
              <Alert className="bg-indigo-500/5 border-indigo-500/20 text-indigo-600 dark:text-indigo-400">
                <Clock className="h-4 w-4" />
                <AlertTitle>
                  <Trans>When the stream ends</Trans>
                </AlertTitle>
                <AlertDescription className="text-xs">
                  <Trans>
                    Runs once after the stream ends and every part has finished
                    its post-processing.
                  </Trans>
                </AlertDescription>
              </Alert>
              {names.session ? (
                <PipelineEditor
                  form={form}
                  name={names.session}
                  stage="session"
                  dagName={dagNames?.session}
                  mode={mode}
                  emptyValue={emptyValue}
                />
              ) : (
                <UnsupportedPipeline>
                  <Trans>
                    Post-processing when the stream ends is not available here.
                  </Trans>
                </UnsupportedPipeline>
              )}
            </div>
          </TabsContent>
        </Tabs>
      </TooltipProvider>
    </StageActionsContext.Provider>
  );
}

function PipelineEditor<TFieldValues extends FieldValues>({
  form,
  name,
  dagName,
  mode,
  emptyValue,
  stage,
}: {
  form: UseFormReturn<TFieldValues>;
  name: Path<TFieldValues>;
  stage: Stage;
  dagName?: string;
  mode: 'json' | 'object';
  emptyValue: 'null' | 'dag';
}) {
  return (
    <Suspense fallback={<EditorFallback />}>
      <PipelineConfigAdapter
        form={form}
        name={name}
        mode={mode}
        dagName={dagName}
        emptyValue={emptyValue}
        stage={stage}
      />
    </Suspense>
  );
}

/** Shown for an entity whose config has no field for that pipeline. */
function UnsupportedPipeline({ children }: { children: ReactNode }) {
  return (
    <div className="p-8 text-center text-muted-foreground border rounded-lg border-dashed">
      {children}
    </div>
  );
}
