import { useState, useEffect, useMemo, memo } from 'react';
import { useInfiniteQuery } from '@tanstack/react-query';
import {
  Search,
  Tag,
  ArrowRight,
  LayoutGrid,
  CheckCircle2,
  Plus,
  Loader2,
  Workflow,
  ChevronDown,
  ChevronUp,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg, plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { motion, AnimatePresence } from 'motion/react';
import { queryKeys } from '@/api/query-keys';
import { useInView } from '@/hooks/use-in-view';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';

import { Button } from '@/components/ui/button';
import { SearchInput } from '@/components/shared/search-input';
import { Badge } from '@/components/ui/badge';
import { ScrollArea } from '@/components/ui/scroll-area';
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from '@/components/ui/sheet';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  getStepBadgeColor,
  getStepIcon,
  PROCESSOR_META,
  resolveProcessorType,
  type ProcessorType,
} from '@/components/pipeline/constants';
import { listJobPresets } from '@/server/functions/job';
import { listPipelinePresets } from '@/server/functions/pipeline';
import type { FileKind, JobPreset, PipelineStep, Stage } from '@/api/schemas';
import {
  findContract,
  formatKinds,
  partitionByFit,
  STAGE_LABELS,
  stageFit,
  useProcessorContracts,
  workflowStageFit,
} from '@/components/pipeline/stage-fit';
import { STAGE_VISUALS } from '@/components/pipeline/stage-visuals';
import {
  getPresetIoFlow,
  getProcessorIntent,
  INTENT_GROUPS,
  summarizePresetConfig,
  type IntentGroup,
  type IntentGroupId,
} from '@/components/pipeline/preset-summary';
import { IoFlowChip } from '@/components/pipeline/step-usage';
import {
  MisplacedStepsGroup,
  type MisplacedItem,
} from './misplaced-steps-group';
import { useStageActions } from './stage-actions-context';
import { cn } from '@/lib/utils';
import {
  getJobPresetDescription,
  getJobPresetName,
  getPipelinePresetDescription,
  getPipelinePresetName,
  isDefaultPreset,
} from '@/components/pipeline/presets/default-presets-i18n';

const INITIAL_VARIANTS_PER_ACTION = 4;

interface StepLibraryProps {
  onAddStep: (step: PipelineStep) => void;
  currentSteps: string[];
  /**
   * Custom trigger element. Omit to render the default Step Library card; pass
   * `null` for externally controlled drawers with no trigger element.
   */
  trigger?: React.ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  selectionMode?: 'add' | 'replace';
  /**
   * Stage the steps are added to. Items that fit another stage better are grouped apart with
   * the reason; without a stage (the Workflows page) every item is listed together.
   */
  stage?: Stage;
}

interface ActionPresetGroup {
  processorKey: string;
  actionLabel: string;
  icon: React.ElementType;
  badgeColor: string;
  skips: FileKind[];
  presets: JobPreset[];
}

interface IntentSection {
  id: IntentGroupId;
  label: string;
  actions: ActionPresetGroup[];
}

function IntentFilterPills({
  intents,
  selected,
  onSelect,
}: {
  intents: readonly IntentGroup[];
  selected: IntentGroupId | null;
  onSelect: (intent: IntentGroupId | null) => void;
}) {
  const { i18n } = useLingui();
  const pillClass = (active: boolean) =>
    cn(
      'h-7 rounded-full px-3 text-xs font-medium transition-all shadow-sm shrink-0',
      active
        ? 'bg-primary text-primary-foreground hover:bg-primary/90 shadow-md ring-2 ring-primary/20 ring-offset-1 ring-offset-background'
        : 'bg-background border border-border/50 hover:bg-muted',
    );

  return (
    <div className="-mx-5 px-5 overflow-hidden">
      <div className="flex gap-1.5 overflow-x-auto no-scrollbar mask-gradient-r py-1">
        <Button
          type="button"
          variant={selected === null ? 'secondary' : 'ghost'}
          size="sm"
          onClick={() => onSelect(null)}
          className={pillClass(selected === null)}
        >
          <Trans>All</Trans>
        </Button>
        {intents.map((intent) => (
          <Button
            type="button"
            key={intent.id}
            variant={selected === intent.id ? 'secondary' : 'ghost'}
            size="sm"
            onClick={() => onSelect(intent.id)}
            className={pillClass(selected === intent.id)}
          >
            {i18n._(intent.label)}
          </Button>
        ))}
      </div>
    </div>
  );
}

function ActionPresetCard({
  action,
  currentStepSet,
  showAllVariants,
  expanded,
  onToggleExpand,
  onAddPreset,
}: {
  action: ActionPresetGroup;
  currentStepSet: ReadonlySet<string>;
  showAllVariants: boolean;
  expanded: boolean;
  onToggleExpand: () => void;
  onAddPreset: (name: string) => void;
}) {
  const { i18n } = useLingui();
  const ActionIcon = action.icon;
  const isExpanded = showAllVariants || expanded;
  const visiblePresets = isExpanded
    ? action.presets
    : action.presets.slice(0, INITIAL_VARIANTS_PER_ACTION);
  const hiddenCount = action.presets.length - visiblePresets.length;

  return (
    <div className="rounded-2xl border border-border/50 bg-card/80 overflow-hidden shadow-sm">
      <div className="flex items-center justify-between gap-3 px-4 py-2.5 border-b border-border/40 bg-muted/20">
        <div className="flex items-center gap-2.5 min-w-0">
          <div
            className={cn(
              'p-1.5 rounded-lg border shrink-0',
              action.badgeColor,
            )}
          >
            <ActionIcon className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <div className="text-sm font-semibold text-foreground truncate">
              {action.actionLabel}
            </div>
            {action.skips.length > 0 && (
              <p className="text-[11px] text-muted-foreground/80">
                <Trans>Skips {formatKinds(i18n, action.skips)} files</Trans>
              </p>
            )}
          </div>
        </div>
        <Badge
          variant="secondary"
          className="text-[10px] h-5 px-2 font-medium shrink-0"
        >
          {action.presets.length}
        </Badge>
      </div>

      <div className="divide-y divide-border/30">
        {visiblePresets.map((preset) => {
          const isAdded = currentStepSet.has(preset.name);
          const isCustom = !isDefaultPreset(preset.id);
          const ioFlow = getPresetIoFlow(i18n, preset.processor, preset.config);
          const summary = summarizePresetConfig(
            i18n,
            preset.processor,
            preset.config,
          );
          const description = getJobPresetDescription(preset, i18n);

          return (
            <button
              type="button"
              key={preset.id}
              onClick={() => onAddPreset(preset.name)}
              className={cn(
                'group w-full flex items-center gap-3 px-4 py-2.5 text-left transition-colors hover:bg-accent/40',
                isAdded && 'bg-green-50/40 dark:bg-green-950/15',
              )}
            >
              <div className="min-w-0 flex-1 space-y-0.5">
                <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                  <span className="max-w-full text-sm font-medium text-foreground truncate">
                    {getJobPresetName(preset, i18n)}
                  </span>
                  {isCustom && (
                    <Badge
                      variant="outline"
                      className="h-4 px-1.5 text-[9px] font-medium"
                    >
                      <Trans>Custom</Trans>
                    </Badge>
                  )}
                  <IoFlowChip flow={ioFlow} />
                </div>
                {(summary || description) && (
                  <p className="text-xs text-muted-foreground/85 line-clamp-1">
                    {summary || description}
                  </p>
                )}
              </div>
              <div className="flex items-center gap-2 shrink-0">
                {isAdded && (
                  <span className="h-5 w-5 rounded-full bg-green-500 flex items-center justify-center text-white shadow-sm">
                    <CheckCircle2 className="h-3 w-3" />
                  </span>
                )}
                <span className="h-7 w-7 rounded-full border border-border/60 bg-background flex items-center justify-center text-muted-foreground group-hover:border-primary/40 group-hover:bg-primary group-hover:text-primary-foreground transition-colors">
                  <Plus className="h-3.5 w-3.5" />
                </span>
              </div>
            </button>
          );
        })}
      </div>

      {!showAllVariants &&
        action.presets.length > INITIAL_VARIANTS_PER_ACTION && (
          <button
            type="button"
            onClick={onToggleExpand}
            className="w-full flex items-center justify-center gap-1.5 py-2 text-xs font-medium text-muted-foreground hover:text-foreground hover:bg-muted/30 border-t border-border/30 transition-colors"
          >
            {isExpanded ? (
              <>
                <ChevronUp className="h-3.5 w-3.5" />
                <Trans>Show fewer</Trans>
              </>
            ) : (
              <>
                <ChevronDown className="h-3.5 w-3.5" />
                <Trans>Show {hiddenCount} more</Trans>
              </>
            )}
          </button>
        )}
    </div>
  );
}

export const StepLibrary = memo(function StepLibrary({
  onAddStep,
  currentSteps,
  trigger,
  open,
  onOpenChange,
  selectionMode = 'add',
  stage,
}: StepLibraryProps) {
  const [search, setSearch] = useState('');
  const [selectedIntent, setSelectedIntent] = useState<IntentGroupId | null>(
    null,
  );
  const [expandedActions, setExpandedActions] = useState<
    Record<string, boolean>
  >({});
  const [internalOpen, setInternalOpen] = useState(false);
  const [activeTab, setActiveTab] = useState('presets');

  const { i18n } = useLingui();
  const reducedMotion = usePrefersReducedMotion();
  const isOpen = open ?? internalOpen;

  const handleOpenChange = (nextOpen: boolean) => {
    if (open === undefined) setInternalOpen(nextOpen);
    onOpenChange?.(nextOpen);
  };

  const { ref: presetsRef, inView: presetsInView } = useInView();
  const { ref: workflowsRef, inView: workflowsInView } = useInView();

  // Fetch up to 100 presets per page so action groups stay intact without
  // splitting built-in variants across pages; infinite scroll handles larger sets.
  const {
    data: presetsData,
    fetchNextPage: fetchNextPresets,
    hasNextPage: hasNextPresets,
    isFetchingNextPage: isFetchingNextPresets,
    isLoading: isLoadingPresets,
  } = useInfiniteQuery({
    queryKey: queryKeys.jobPresets.infinite({ limit: 100 }),
    queryFn: ({ pageParam }) =>
      listJobPresets({
        data: {
          limit: 100,
          offset: pageParam,
        },
      }),
    getNextPageParam: (lastPage) => {
      const nextOffset = lastPage.offset + lastPage.limit;
      return nextOffset < lastPage.total ? nextOffset : undefined;
    },
    initialPageParam: 0,
    // Keep the initial fetch eager when rendering the default trigger card so its
    // available-presets count populates; externally triggered drawers load on open.
    enabled: (trigger === undefined || isOpen) && activeTab === 'presets',
  });

  // Fetch Pipeline Presets (Workflows)
  const {
    data: workflowsData,
    fetchNextPage: fetchNextWorkflows,
    hasNextPage: hasNextWorkflows,
    isFetchingNextPage: isFetchingNextWorkflows,
    isLoading: isLoadingWorkflows,
  } = useInfiniteQuery({
    queryKey: queryKeys.pipeline.workflows.infinite({ search }),
    queryFn: ({ pageParam }) =>
      listPipelinePresets({
        data: {
          search: search || undefined,
          limit: 20,
          offset: pageParam,
        },
      }),
    getNextPageParam: (lastPage) => {
      const nextOffset = lastPage.offset + lastPage.limit;
      return nextOffset < lastPage.total ? nextOffset : undefined;
    },
    initialPageParam: 0,
    enabled: isOpen && activeTab === 'workflows',
  });

  useEffect(() => {
    if (
      isOpen &&
      activeTab === 'presets' &&
      (presetsInView || search.trim().length > 0 || selectedIntent !== null) &&
      hasNextPresets &&
      !isFetchingNextPresets
    ) {
      void fetchNextPresets();
    }
  }, [
    isOpen,
    activeTab,
    presetsInView,
    search,
    selectedIntent,
    hasNextPresets,
    isFetchingNextPresets,
    fetchNextPresets,
  ]);

  useEffect(() => {
    if (
      activeTab === 'workflows' &&
      workflowsInView &&
      hasNextWorkflows &&
      !isFetchingNextWorkflows
    ) {
      void fetchNextWorkflows();
    }
  }, [
    activeTab,
    workflowsInView,
    hasNextWorkflows,
    isFetchingNextWorkflows,
    fetchNextWorkflows,
  ]);

  const allPresets = useMemo(
    () => presetsData?.pages.flatMap((page) => page.presets) ?? [],
    [presetsData],
  );
  const workflows = useMemo(
    () => workflowsData?.pages.flatMap((page) => page.presets) ?? [],
    [workflowsData],
  );

  const handleAddPreset = (name: string) => {
    onAddStep({ type: 'preset', name });
  };

  const handleAddWorkflow = (name: string) => {
    onAddStep({ type: 'workflow', name });
  };

  const contracts = useProcessorContracts(stage !== undefined);
  const stageActions = useStageActions();
  const replacing = selectionMode === 'replace';

  // Client-side filtering matches raw names, translated preset/action names,
  // descriptions, and plain config summaries so searching works in every locale.
  const filteredPresets = useMemo(() => {
    const needle = search.trim().toLowerCase();
    return allPresets.filter((preset) => {
      if (
        selectedIntent &&
        getProcessorIntent(preset.processor) !== selectedIntent
      ) {
        return false;
      }
      if (!needle) return true;
      const type = resolveProcessorType(preset.processor);
      const actionLabel = type
        ? i18n._(PROCESSOR_META[type].label)
        : preset.processor;
      const summary = summarizePresetConfig(
        i18n,
        preset.processor,
        preset.config,
      );
      const haystack = [
        preset.name,
        getJobPresetName(preset, i18n),
        preset.description ?? '',
        getJobPresetDescription(preset, i18n),
        preset.processor,
        actionLabel,
        summary ?? '',
      ]
        .join(' ')
        .toLowerCase();
      return haystack.includes(needle);
    });
  }, [allPresets, search, selectedIntent, i18n]);

  const availableIntents = useMemo(() => {
    const present = new Set(
      allPresets.map((preset) => getProcessorIntent(preset.processor)),
    );
    return INTENT_GROUPS.filter((group) => present.has(group.id));
  }, [allPresets]);

  const presetGroups = useMemo(
    () =>
      partitionByFit(filteredPresets, (preset) =>
        stage
          ? stageFit(findContract(contracts, preset.processor), stage)
          : null,
      ),
    [filteredPresets, contracts, stage],
  );

  const currentStepSet = useMemo(() => new Set(currentSteps), [currentSteps]);

  // Nest fitting presets under their action, grouped by user intent.
  // Custom presets and already-added presets appear first inside each action.
  const intentSections: IntentSection[] = useMemo(() => {
    const byProcessor = new Map<
      string,
      { skips: FileKind[]; presets: JobPreset[] }
    >();
    for (const { item: preset, skips } of presetGroups.fitting) {
      const key = resolveProcessorType(preset.processor) ?? preset.processor;
      const existing = byProcessor.get(key);
      if (existing) {
        existing.presets.push(preset);
      } else {
        byProcessor.set(key, { skips, presets: [preset] });
      }
    }

    const sortPresets = (presets: JobPreset[]) =>
      [...presets].sort((a, b) => {
        const aCustom = !isDefaultPreset(a.id);
        const bCustom = !isDefaultPreset(b.id);
        if (aCustom !== bCustom) return aCustom ? -1 : 1;
        const aAdded = currentStepSet.has(a.name);
        const bAdded = currentStepSet.has(b.name);
        if (aAdded !== bAdded) return aAdded ? -1 : 1;
        return getJobPresetName(a, i18n).localeCompare(
          getJobPresetName(b, i18n),
        );
      });

    const sections: IntentSection[] = [];
    const placedProcessors = new Set<string>();

    for (const intent of INTENT_GROUPS) {
      const actions: ActionPresetGroup[] = [];
      for (const proc of intent.processors) {
        const entry = byProcessor.get(proc);
        if (!entry) continue;
        placedProcessors.add(proc);
        const meta = PROCESSOR_META[proc as ProcessorType];
        actions.push({
          processorKey: proc,
          actionLabel: i18n._(meta.label),
          icon: meta.icon,
          badgeColor: getStepBadgeColor(proc),
          skips: entry.skips,
          presets: sortPresets(entry.presets),
        });
      }
      if (actions.length > 0) {
        sections.push({
          id: intent.id,
          label: i18n._(intent.label),
          actions,
        });
      }
    }

    // Any unknown processor from a newer backend falls back to `custom`.
    const extraActions: ActionPresetGroup[] = [];
    for (const [proc, entry] of byProcessor.entries()) {
      if (placedProcessors.has(proc)) continue;
      extraActions.push({
        processorKey: proc,
        actionLabel: proc,
        icon: getStepIcon(proc),
        badgeColor: getStepBadgeColor(proc),
        skips: entry.skips,
        presets: sortPresets(entry.presets),
      });
    }
    if (extraActions.length > 0) {
      const customSection = sections.find((section) => section.id === 'custom');
      if (customSection) {
        customSection.actions.push(...extraActions);
      } else {
        const customMeta = INTENT_GROUPS.find(
          (group) => group.id === 'custom',
        )!;
        sections.push({
          id: 'custom',
          label: i18n._(customMeta.label),
          actions: extraActions,
        });
      }
    }

    return sections;
  }, [presetGroups.fitting, currentStepSet, i18n]);

  const workflowGroups = useMemo(
    () =>
      partitionByFit(workflows, (workflow) =>
        stage ? workflowStageFit(workflow.compatible_stages, stage) : null,
      ),
    [workflows, stage],
  );

  const addThere = (target: Stage | null, step: PipelineStep) =>
    target && stageActions?.canEdit(target)
      ? () => {
          stageActions.addStep(target, step);
          handleOpenChange(false);
        }
      : undefined;

  const inheritsThere = (target: Stage | null) =>
    !!target && !!stageActions?.inherits(target);

  const misplacedPresets: MisplacedItem[] = presetGroups.misplaced.map(
    ({ item: preset, suggested }) => {
      const needs = findContract(contracts, preset.processor)?.needs;
      return {
        key: preset.id,
        icon: getStepIcon(preset.processor),
        name: getJobPresetName(preset, i18n),
        suggested,
        needsVideoWithChat: needs === 'video_with_chat',
        needsAllParts: needs === 'all_parts',
        onAddHere: () => handleAddPreset(preset.name),
        onAddThere: addThere(suggested, { type: 'preset', name: preset.name }),
        addThereReplacesInherited: inheritsThere(suggested),
      };
    },
  );
  const misplacedWorkflows: MisplacedItem[] = workflowGroups.misplaced.map(
    ({ item: workflow, suggested }) => ({
      key: workflow.id,
      icon: Workflow,
      name: getPipelinePresetName(workflow, i18n),
      suggested,
      isWorkflow: true,
      onAddHere: () => handleAddWorkflow(workflow.name),
      addThereReplacesInherited: inheritsThere(suggested),
      onAddThere: addThere(suggested, {
        type: 'workflow',
        name: workflow.name,
      }),
    }),
  );

  const showAllVariants = Boolean(search.trim()) || selectedIntent !== null;

  const workflowItemMotion = reducedMotion
    ? { initial: false as const, animate: { opacity: 1 } }
    : {
        initial: { opacity: 0, y: 10 },
        animate: {
          opacity: 1,
          y: 0,
          transition: { type: 'spring', stiffness: 300, damping: 24 } as const,
        },
        exit: { opacity: 0, scale: 0.93, transition: { duration: 0.15 } },
      };

  const stageVisual = stage ? STAGE_VISUALS[stage] : null;

  return (
    <Sheet open={isOpen} onOpenChange={handleOpenChange}>
      {trigger !== null && (
        <SheetTrigger asChild>
          {trigger ? (
            trigger
          ) : (
            <div className="group relative overflow-hidden rounded-2xl border border-border/40 bg-gradient-to-br from-background/50 to-background/20 backdrop-blur-xl transition-all hover:border-primary/20 cursor-pointer hover:shadow-lg hover:shadow-primary/5">
              <div className="absolute inset-x-0 top-0 h-0.5 bg-gradient-to-r from-transparent via-primary/40 to-transparent opacity-0 group-hover:opacity-100 transition-opacity duration-700" />
              <div className="p-6 space-y-4">
                <div className="flex items-center justify-between pb-2 border-b border-border/40">
                  <div className="flex items-center gap-2">
                    <div className="p-1.5 rounded-md bg-primary/10 ring-1 ring-primary/20">
                      <LayoutGrid className="h-4 w-4 text-primary" />
                    </div>
                    <h3 className="font-semibold tracking-tight text-foreground">
                      <Trans>Step Library</Trans>
                    </h3>
                  </div>
                  <div className="h-6 w-6 rounded-full bg-muted/50 flex items-center justify-center group-hover:bg-primary/10 transition-colors">
                    <ArrowRight className="h-3.5 w-3.5 text-muted-foreground group-hover:text-primary group-hover:translate-x-0.5 transition-all" />
                  </div>
                </div>
                <div className="text-sm text-muted-foreground leading-relaxed">
                  <Trans>
                    Browse action presets and workflows to add as steps.
                  </Trans>
                </div>
                <div className="flex items-center gap-2 text-xs font-medium text-muted-foreground/70 pt-1">
                  <Tag className="h-3 w-3" />
                  <span>
                    {t(
                      i18n,
                    )`${plural(presetsData?.pages[0]?.total ?? 0, { one: '# Action Preset Available', other: '# Action Presets Available' })}`}
                  </span>
                </div>
              </div>
            </div>
          )}
        </SheetTrigger>
      )}
      <SheetContent
        side="left"
        className="w-full sm:max-w-[640px] flex flex-col p-0 gap-0 border-r border-border/60 bg-background/95 backdrop-blur-2xl shadow-2xl overflow-hidden"
      >
        <Tabs
          value={activeTab}
          onValueChange={setActiveTab}
          className="flex-1 min-h-0 flex flex-col gap-0 overflow-hidden"
        >
          <SheetHeader className="shrink-0 px-5 py-4 border-b border-border/40 gap-3 bg-muted/5">
            <div className="space-y-1 pr-7">
              <div className="flex flex-wrap items-center gap-2">
                <SheetTitle className="text-lg font-bold tracking-tight">
                  {selectionMode === 'replace' ? (
                    <Trans>Replace Step</Trans>
                  ) : (
                    <Trans>Add Step</Trans>
                  )}
                </SheetTitle>
                {stage && stageVisual && (
                  <span
                    className={cn(
                      'inline-flex items-center gap-1.5 rounded-full border pl-1 pr-2.5 py-0.5 text-[11px] font-semibold leading-snug',
                      stageVisual.badgeClass,
                    )}
                  >
                    <span className="inline-flex h-4 w-4 items-center justify-center rounded-full bg-current/15 text-[10px] font-bold">
                      {stageVisual.number}
                    </span>
                    <span>{i18n._(STAGE_LABELS[stage])}</span>
                    <span aria-hidden="true" className="opacity-45 font-normal">
                      ·
                    </span>
                    <span className="font-normal opacity-85">
                      {i18n._(stageVisual.arrivesLabel)}
                    </span>
                  </span>
                )}
              </div>
              <SheetDescription className="text-xs">
                {selectionMode === 'replace' ? (
                  <Trans>
                    Choose an action preset or workflow to use for this step.
                  </Trans>
                ) : (
                  <Trans>
                    Choose an action preset or workflow to add as a step.
                  </Trans>
                )}
              </SheetDescription>
            </div>

            <TabsList className="grid w-full grid-cols-2">
              <TabsTrigger value="presets">
                <Trans>Action presets</Trans>
              </TabsTrigger>
              <TabsTrigger value="workflows">
                <Trans>Workflows</Trans>
              </TabsTrigger>
            </TabsList>

            <SearchInput
              defaultValue={search}
              onSearch={setSearch}
              placeholder={i18n._(msg`Search by name or description...`)}
            />

            {activeTab === 'presets' && availableIntents.length > 0 && (
              <IntentFilterPills
                intents={availableIntents}
                selected={selectedIntent}
                onSelect={setSelectedIntent}
              />
            )}
          </SheetHeader>

          <TabsContent
            value="presets"
            className="flex-1 min-h-0 flex flex-col bg-muted/5 data-[state=inactive]:hidden"
          >
            <ScrollArea className="flex-1 min-h-0">
              <div className="@container px-5 py-4 space-y-5">
                {isLoadingPresets ? (
                  <div className="flex flex-col items-center justify-center py-20 space-y-4">
                    <Loader2 className="h-8 w-8 text-primary animate-spin" />
                    <p className="text-sm text-muted-foreground">
                      <Trans>Loading presets...</Trans>
                    </p>
                  </div>
                ) : (
                  <>
                    {intentSections.map((section) => (
                      <section key={section.id} className="space-y-3">
                        {selectedIntent === null && (
                          <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                            {section.label}
                          </h4>
                        )}
                        <div className="space-y-3">
                          {section.actions.map((action) => (
                            <ActionPresetCard
                              key={action.processorKey}
                              action={action}
                              currentStepSet={currentStepSet}
                              showAllVariants={showAllVariants}
                              expanded={Boolean(
                                expandedActions[action.processorKey],
                              )}
                              onToggleExpand={() =>
                                setExpandedActions((prev) => ({
                                  ...prev,
                                  [action.processorKey]:
                                    !prev[action.processorKey],
                                }))
                              }
                              onAddPreset={handleAddPreset}
                            />
                          ))}
                        </div>
                      </section>
                    ))}

                    <MisplacedStepsGroup
                      items={misplacedPresets}
                      replacing={replacing}
                    />

                    {filteredPresets.length === 0 && !isLoadingPresets && (
                      <div className="flex flex-col items-center justify-center py-20 text-center space-y-3 opacity-60">
                        <Search className="h-10 w-10 text-muted-foreground/40" />
                        <div className="space-y-1">
                          <p className="font-medium text-foreground">
                            <Trans>No presets found</Trans>
                          </p>
                          <p className="text-sm text-muted-foreground">
                            <Trans>Try adjusting your search or filters</Trans>
                          </p>
                        </div>
                      </div>
                    )}

                    {hasNextPresets && (
                      <div
                        ref={presetsRef}
                        className="flex justify-center py-6"
                      >
                        {isFetchingNextPresets && (
                          <div className="flex items-center gap-2 text-muted-foreground text-sm">
                            <Loader2 className="h-4 w-4 animate-spin" />
                            <Trans>Loading more...</Trans>
                          </div>
                        )}
                      </div>
                    )}
                  </>
                )}
              </div>
            </ScrollArea>
          </TabsContent>

          <TabsContent
            value="workflows"
            className="flex-1 min-h-0 flex flex-col bg-muted/5 data-[state=inactive]:hidden"
          >
            <ScrollArea className="flex-1 min-h-0">
              <div className="@container px-5 py-4">
                {isLoadingWorkflows ? (
                  <div className="flex flex-col items-center justify-center py-20 space-y-4">
                    <Loader2 className="h-8 w-8 text-primary animate-spin" />
                    <p className="text-sm text-muted-foreground">
                      <Trans>Loading workflows...</Trans>
                    </p>
                  </div>
                ) : (
                  <>
                    <div className="grid grid-cols-1 @md:grid-cols-2 gap-3.5">
                      <AnimatePresence mode="popLayout" initial={false}>
                        {workflowGroups.fitting.map(({ item: workflow }) => {
                          const isAdded = currentStepSet.has(workflow.name);

                          return (
                            <motion.button
                              type="button"
                              layout={!reducedMotion}
                              key={workflow.id}
                              {...workflowItemMotion}
                              onClick={() => handleAddWorkflow(workflow.name)}
                              className={cn(
                                'group flex flex-col text-left gap-3 p-4 rounded-2xl border bg-card hover:bg-accent/5 transition-all relative overflow-hidden min-w-0',
                                'border-border/50 hover:border-primary/30',
                                'shadow-sm hover:shadow-md hover:shadow-primary/5',
                                isAdded &&
                                  'ring-1 ring-green-500/30 bg-green-50/50 dark:bg-green-950/10',
                              )}
                            >
                              <div className="flex items-center justify-between w-full relative z-10">
                                <div
                                  className={cn(
                                    'p-2 rounded-xl border shadow-sm transition-transform group-hover:scale-105 duration-300',
                                    'bg-gradient-to-br from-background to-muted',
                                    isAdded
                                      ? 'border-green-200 dark:border-green-800 text-green-600 dark:text-green-400'
                                      : 'border-border/50 text-foreground/80',
                                  )}
                                >
                                  <Workflow className="h-4 w-4" />
                                </div>
                                <div className="flex items-center gap-1.5 shrink-0">
                                  {isAdded && (
                                    <span className="h-5 w-5 rounded-full bg-green-500 flex items-center justify-center text-white shadow-sm">
                                      <CheckCircle2 className="h-3 w-3" />
                                    </span>
                                  )}
                                  <span className="h-7 w-7 rounded-full border border-border/60 bg-background flex items-center justify-center text-muted-foreground group-hover:border-primary/40 group-hover:bg-primary group-hover:text-primary-foreground transition-colors">
                                    <Plus className="h-3.5 w-3.5" />
                                  </span>
                                </div>
                              </div>

                              <div className="space-y-1 relative z-10 w-full min-w-0">
                                <div className="font-semibold text-sm tracking-tight text-foreground truncate">
                                  {getPipelinePresetName(workflow, i18n)}
                                </div>
                                {getPipelinePresetDescription(
                                  workflow,
                                  i18n,
                                ) && (
                                  <p className="text-xs text-muted-foreground/80 line-clamp-2 leading-relaxed min-h-9">
                                    {getPipelinePresetDescription(
                                      workflow,
                                      i18n,
                                    )}
                                  </p>
                                )}
                                {!getPipelinePresetDescription(
                                  workflow,
                                  i18n,
                                ) && <div className="h-9" />}
                              </div>

                              <div
                                className={cn(
                                  'absolute inset-0 opacity-0 group-hover:opacity-100 transition-opacity duration-500 pointer-events-none',
                                  'bg-gradient-to-br from-transparent via-transparent to-primary/5',
                                )}
                              />
                            </motion.button>
                          );
                        })}
                      </AnimatePresence>
                    </div>

                    <MisplacedStepsGroup
                      items={misplacedWorkflows}
                      replacing={replacing}
                    />

                    {workflows.length === 0 && !isLoadingWorkflows && (
                      <div className="flex flex-col items-center justify-center py-20 text-center space-y-3 opacity-60">
                        <Search className="h-10 w-10 text-muted-foreground/40" />
                        <div className="space-y-1">
                          <p className="font-medium text-foreground">
                            <Trans>No workflows found</Trans>
                          </p>
                          <p className="text-sm text-muted-foreground">
                            <Trans>Try adjusting your search or filters</Trans>
                          </p>
                        </div>
                      </div>
                    )}

                    {hasNextWorkflows && (
                      <div
                        ref={workflowsRef}
                        className="flex justify-center py-6"
                      >
                        {isFetchingNextWorkflows && (
                          <div className="flex items-center gap-2 text-muted-foreground text-sm">
                            <Loader2 className="h-4 w-4 animate-spin" />
                            <Trans>Loading more...</Trans>
                          </div>
                        )}
                      </div>
                    )}
                  </>
                )}
              </div>
            </ScrollArea>
          </TabsContent>
        </Tabs>
        <div className="shrink-0 px-5 py-2.5 border-t border-border/40 bg-muted/10 text-xs text-center text-muted-foreground/70">
          <Trans>Click to add. You can reorder steps in the editor.</Trans>
        </div>
      </SheetContent>
    </Sheet>
  );
});
