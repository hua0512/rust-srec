import { createLazyFileRoute } from '@tanstack/react-router';
import { zodResolver } from '@hookform/resolvers/zod';
import { AnimatePresence, motion } from 'motion/react';
import { queryKeys } from '@/api/query-keys';
import { GlobalConfigFormSchema, type Stage } from '@/api/schemas';
import { getGlobalConfig, updateGlobalConfig } from '@/server/functions';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Form } from '@/components/ui/form';
import { toast } from 'sonner';
import { z } from 'zod';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { Skeleton } from '@/components/ui/skeleton';
import {
  get,
  useForm,
  useFormState,
  useWatch,
  type Control,
  type FieldErrors,
} from 'react-hook-form';
import {
  useMemo,
  useCallback,
  useEffect,
  useState,
  lazy,
  Suspense,
  type ComponentType,
  type ReactNode,
} from 'react';
import {
  Cpu,
  FolderOutput,
  Globe,
  History,
  Layers,
  Loader2,
  Network,
  RotateCcw,
  Save,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { SettingsCard } from '@/components/config/settings-card';
import { SettingsCardSkeleton } from '@/components/config/settings-card-skeleton';
import { FileConfigCard } from '@/components/config/global/file-config-card';
import { ResourceLimitsCard } from '@/components/config/global/resource-limits-card';
import { ConcurrencyCard } from '@/components/config/global/concurrency-card';
import { NetworkSystemCard } from '@/components/config/global/network-system-card';
import { RetentionCard } from '@/components/config/global/retention-card';
import { GlobalDanmuStatisticsCard } from '@/components/config/global/danmu-statistics-card';
import { QueryError } from '@/components/shared/query-error';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { danmuStatisticsFormValue } from '@/components/config/shared/danmu-statistics-value';
import { invalidateLintReport } from '@/components/pipeline/review/use-lint-report';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { cn } from '@/lib/utils';

const PipelineConfigCard = lazy(() =>
  import('@/components/config/global/pipeline-config-card').then((m) => ({
    default: m.PipelineConfigCard,
  })),
);

export type GlobalSettingsTab =
  | 'recording'
  | 'pipeline'
  | 'execution'
  | 'network'
  | 'retention';

type GlobalConfig = z.infer<typeof GlobalConfigFormSchema>;
type GlobalConfigFormInput = z.input<typeof GlobalConfigFormSchema>;
type GlobalConfigFormValues = z.output<typeof GlobalConfigFormSchema>;

interface TabDefinition {
  id: GlobalSettingsTab;
  icon: ComponentType<{ className?: string }>;
  label: ReactNode;
  fieldPaths: readonly (keyof GlobalConfigFormInput)[];
}

const TAB_DEFS: readonly TabDefinition[] = [
  {
    id: 'recording',
    icon: FolderOutput,
    label: <Trans context="global-settings-tab">Recording</Trans>,
    fieldPaths: [
      'record_danmu',
      'auto_thumbnail',
      'output_folder',
      'output_filename_template',
      'output_file_format',
      'min_segment_size_bytes',
      'max_download_duration_secs',
      'max_part_size_bytes',
    ],
  },
  {
    id: 'pipeline',
    icon: Layers,
    label: <Trans>Post-processing</Trans>,
    fieldPaths: [
      'pipeline',
      'paired_segment_pipeline',
      'session_complete_pipeline',
    ],
  },
  {
    id: 'execution',
    icon: Cpu,
    label: <Trans>Execution</Trans>,
    fieldPaths: [
      'max_concurrent_downloads',
      'max_concurrent_uploads',
      'max_concurrent_cpu_jobs',
      'max_concurrent_io_jobs',
      'queue_freshness_threshold_ms',
      'pipeline_cpu_job_timeout_secs',
      'pipeline_io_job_timeout_secs',
      'pipeline_execute_timeout_secs',
      'default_download_engine',
      'gpu_health_probe_interval_secs',
    ],
  },
  {
    id: 'network',
    icon: Network,
    label: <Trans>Network</Trans>,
    fieldPaths: [
      'streamer_check_delay_ms',
      'offline_check_delay_ms',
      'offline_check_count',
      'proxy_route',
      'stream_proxy_allow_private_targets',
      'public_url',
    ],
  },
  {
    id: 'retention',
    icon: History,
    label: <Trans context="global-settings-tab">Retention &amp; Chat</Trans>,
    fieldPaths: [
      'output_retention_days',
      'output_retention_delete_files',
      'job_history_retention_days',
      'notification_event_log_retention_days',
      'danmu_statistics',
    ],
  },
];

function hasDirtyValue(val: unknown): boolean {
  if (val === true) return true;
  if (Array.isArray(val)) return val.some(hasDirtyValue);
  if (val && typeof val === 'object') {
    return Object.values(val).some(hasDirtyValue);
  }
  return false;
}

function resolveGlobalTab(
  tab?: GlobalSettingsTab,
  stage?: Stage,
): GlobalSettingsTab {
  return tab ?? (stage ? 'pipeline' : 'recording');
}

function tabHasError(
  tab: TabDefinition,
  errors: FieldErrors<GlobalConfigFormInput>,
): boolean {
  return tab.fieldPaths.some((path) => Boolean(get(errors, path)));
}

function PipelineSkeletonBody() {
  return (
    <div className="space-y-4">
      <Skeleton className="h-10 w-full rounded-xl" />
      <Skeleton className="h-12 w-full rounded-xl" />
      <div className="grid grid-cols-1 @3xl:grid-cols-3 gap-4">
        <Skeleton className="h-64 w-full rounded-2xl" />
        <Skeleton className="h-64 w-full rounded-2xl" />
        <Skeleton className="h-64 w-full rounded-2xl" />
      </div>
      <Skeleton className="h-12 w-full rounded-xl" />
    </div>
  );
}

function GlobalSettingsHeaderSkeleton() {
  return (
    <Card className="@container overflow-hidden py-0 gap-0">
      <div className="px-5 py-4 sm:px-6 border-b border-border/50 flex items-center gap-3.5">
        <Skeleton className="h-10 w-10 rounded-xl shrink-0" />
        <div className="space-y-1.5">
          <Skeleton className="h-5 w-36" />
          <Skeleton className="h-3.5 w-72 max-w-full" />
        </div>
      </div>
      <div className="px-3 py-2 sm:px-4 bg-muted/20 flex items-center gap-1.5 overflow-x-auto no-scrollbar">
        {[1, 2, 3, 4, 5].map((i) => (
          <Skeleton key={i} className="h-9 w-28 rounded-lg shrink-0" />
        ))}
      </div>
    </Card>
  );
}

function TabLoadingSkeleton({ tab }: { tab: GlobalSettingsTab }) {
  switch (tab) {
    case 'recording':
      return (
        <div className="space-y-6">
          <SettingsCardSkeleton sections={[5]} />
          <SettingsCardSkeleton sections={[3]} />
        </div>
      );
    case 'pipeline':
      return (
        <SettingsCardSkeleton sections={[]}>
          <PipelineSkeletonBody />
        </SettingsCardSkeleton>
      );
    case 'execution':
      return <SettingsCardSkeleton sections={[3, 2, 1]} />;
    case 'network':
      return <SettingsCardSkeleton sections={[2, 2, 1]} />;
    case 'retention':
      return (
        <div className="space-y-6">
          <SettingsCardSkeleton sections={[2, 2]} />
          <SettingsCardSkeleton sections={[1, 2, 2, 1]} />
        </div>
      );
  }
}

export const Route = createLazyFileRoute('/_authed/_dashboard/config/global')({
  component: GlobalConfigPage,
});

function GlobalConfigPage() {
  const { tab, stage } = Route.useSearch();
  const {
    data: config,
    isLoading,
    error,
    refetch,
  } = useQuery({
    queryKey: queryKeys.config.global(),
    queryFn: () => getGlobalConfig(),
  });

  const resolvedInitialTab = resolveGlobalTab(tab, stage);

  if (error && !config) {
    return (
      <SettingsCard
        title={<Trans>Global Settings</Trans>}
        description={
          <Trans>
            Default settings inherited by platforms, templates, and streamers
            unless overridden.
          </Trans>
        }
        icon={Globe}
        tone="hero"
      >
        <QueryError
          title={<Trans>Failed to load global settings</Trans>}
          error={error}
          onRetry={() => void refetch()}
        />
      </SettingsCard>
    );
  }

  if (isLoading || !config) {
    return (
      <div className="@container space-y-6 pb-20">
        <GlobalSettingsHeaderSkeleton />
        <TabLoadingSkeleton tab={resolvedInitialTab} />
      </div>
    );
  }

  return (
    <GlobalConfigForm config={config} initialTab={tab} initialStage={stage} />
  );
}

function toFormValues(config: GlobalConfig) {
  return {
    ...config,
    danmu_statistics: danmuStatisticsFormValue(config.danmu_statistics),
    public_url: config.public_url ?? '',
    pipeline: config.pipeline ?? null,
    session_complete_pipeline: config.session_complete_pipeline ?? null,
    paired_segment_pipeline: config.paired_segment_pipeline ?? null,
  };
}

function PipelineStepCountBadge({
  control,
}: {
  control: Control<GlobalConfigFormInput>;
}) {
  const [perSegment, paired, session] = useWatch({
    control,
    name: ['pipeline', 'paired_segment_pipeline', 'session_complete_pipeline'],
  });
  const total =
    (perSegment?.steps?.length ?? 0) +
    (paired?.steps?.length ?? 0) +
    (session?.steps?.length ?? 0);

  if (total === 0) return null;

  return (
    <Badge
      variant="secondary"
      className="h-4.5 min-w-4.5 px-1.5 font-mono text-[10px] leading-none"
    >
      {total}
    </Badge>
  );
}

function GlobalTabTrigger({
  tab,
  control,
  badge,
}: {
  tab: TabDefinition;
  control: Control<GlobalConfigFormInput>;
  badge?: ReactNode;
}) {
  const { errors, dirtyFields } = useFormState({ control });
  const hasError = tabHasError(tab, errors);
  const isTabDirty =
    !hasError &&
    tab.fieldPaths.some((path) => hasDirtyValue(get(dirtyFields, path)));
  const Icon = tab.icon;

  return (
    <TabsTrigger
      value={tab.id}
      aria-invalid={hasError || undefined}
      className={cn(
        'flex-none gap-2 px-3 py-2 h-9 rounded-lg text-xs sm:text-[13px] font-medium text-muted-foreground hover:text-foreground transition-all shrink-0 cursor-pointer',
        'data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow-xs data-[state=active]:border-border/60',
      )}
    >
      <Icon className="h-3.5 w-3.5 sm:h-4 sm:w-4 shrink-0" aria-hidden="true" />
      <span>{tab.label}</span>
      {badge}
      {hasError ? (
        <span
          className="size-1.5 rounded-full bg-destructive shrink-0"
          aria-hidden="true"
        />
      ) : isTabDirty ? (
        <span
          className="size-1.5 rounded-full bg-primary shrink-0"
          aria-hidden="true"
        />
      ) : null}
    </TabsTrigger>
  );
}

export function GlobalConfigForm({
  config,
  initialTab,
  initialStage,
}: {
  config: GlobalConfig;
  initialTab?: GlobalSettingsTab;
  initialStage?: Stage;
}) {
  const queryClient = useQueryClient();
  const { i18n } = useLingui();
  const prefersReducedMotion = usePrefersReducedMotion();

  const [activeTab, setActiveTab] = useState<GlobalSettingsTab>(() =>
    resolveGlobalTab(initialTab, initialStage),
  );
  const [linkedStage, setLinkedStage] = useState(initialStage);
  const clearLinkedStage = useCallback(() => setLinkedStage(undefined), []);

  useEffect(() => {
    if (initialTab || initialStage) {
      setActiveTab(resolveGlobalTab(initialTab, initialStage));
    }
    if (initialStage) {
      setLinkedStage(initialStage);
    }
  }, [initialTab, initialStage]);

  const defaultValues = useMemo(() => toFormValues(config), [config]);

  // The schema fills several fields in with defaults, so its input type leaves them
  // optional while submit handlers receive the parsed shape.
  const form = useForm<GlobalConfigFormInput, unknown, GlobalConfigFormValues>({
    resolver: zodResolver(GlobalConfigFormSchema),
    defaultValues,
    values: defaultValues,
    reValidateMode: 'onBlur',
  });

  const updateMutation = useMutation({
    mutationFn: (data: GlobalConfigFormValues) => updateGlobalConfig({ data }),
    onSuccess: (saved) => {
      toast.success(i18n._(msg`Settings updated successfully`));
      queryClient.setQueryData(queryKeys.config.global(), saved);
      void invalidateLintReport(queryClient);
      // Reset explicitly rather than through `values`: a save that leaves the stored config as it
      // was hands `values` an equal object, which react-hook-form ignores, and the form would stay
      // dirty after a successful save.
      form.reset(toFormValues(saved));
    },
    onError: (error) => {
      toast.error(error.message || i18n._(msg`Failed to update settings`));
    },
  });

  const { isDirty } = useFormState({ control: form.control });
  const isPending = updateMutation.isPending;

  const onSubmit = useCallback(
    (data: GlobalConfigFormValues) => {
      updateMutation.mutate(data);
    },
    [updateMutation],
  );

  const onInvalid = useCallback(
    (errors: FieldErrors<GlobalConfigFormInput>) => {
      const activeDef = TAB_DEFS.find((tab) => tab.id === activeTab);
      if (activeDef && tabHasError(activeDef, errors)) return;

      const firstInvalidTab = TAB_DEFS.find((tab) => tabHasError(tab, errors));
      if (firstInvalidTab) {
        setActiveTab(firstInvalidTab.id);
      }
    },
    [activeTab],
  );

  const handleDiscard = useCallback(() => {
    form.reset(defaultValues);
  }, [form, defaultValues]);

  const barVisible = isDirty || isPending;

  return (
    <Form {...form}>
      {/* Settings only take effect once saved, so leaving with edits in place
          would lose them silently. */}
      <UnsavedChangesGuard when={isDirty && !isPending} />
      <form
        id="global-config-form"
        onSubmit={form.handleSubmit(onSubmit, onInvalid)}
        className="@container pb-24"
      >
        <Tabs
          value={activeTab}
          onValueChange={(value) => setActiveTab(value as GlobalSettingsTab)}
          className="gap-6"
        >
          <SettingsCard
            title={<Trans>Global Settings</Trans>}
            description={
              <Trans>
                Default settings inherited by platforms, templates, and
                streamers unless overridden.
              </Trans>
            }
            icon={Globe}
            tone="hero"
            footer={
              <div className="px-3 py-2 sm:px-4 bg-muted/20">
                <TabsList className="h-auto bg-transparent p-0 gap-1 flex w-full overflow-x-auto no-scrollbar justify-start">
                  {TAB_DEFS.map((tab) => (
                    <GlobalTabTrigger
                      key={tab.id}
                      tab={tab}
                      control={form.control}
                      badge={
                        tab.id === 'pipeline' ? (
                          <PipelineStepCountBadge control={form.control} />
                        ) : undefined
                      }
                    />
                  ))}
                </TabsList>
              </div>
            }
          />

          <TabsContent
            value="recording"
            className="mt-0 space-y-6 focus-visible:outline-none"
          >
            <FileConfigCard />
            <ResourceLimitsCard />
          </TabsContent>

          <TabsContent
            value="pipeline"
            className="mt-0 space-y-6 focus-visible:outline-none"
          >
            <Suspense
              fallback={
                <SettingsCardSkeleton sections={[]}>
                  <PipelineSkeletonBody />
                </SettingsCardSkeleton>
              }
            >
              <PipelineConfigCard
                initialStage={linkedStage}
                onInitialStageShown={clearLinkedStage}
              />
            </Suspense>
          </TabsContent>

          <TabsContent
            value="execution"
            className="mt-0 space-y-6 focus-visible:outline-none"
          >
            <ConcurrencyCard />
          </TabsContent>

          <TabsContent
            value="network"
            className="mt-0 space-y-6 focus-visible:outline-none"
          >
            <NetworkSystemCard />
          </TabsContent>

          <TabsContent
            value="retention"
            className="mt-0 space-y-6 focus-visible:outline-none"
          >
            <RetentionCard />
            <GlobalDanmuStatisticsCard />
          </TabsContent>
        </Tabs>

        <AnimatePresence>
          {barVisible && (
            <motion.div
              initial={
                prefersReducedMotion ? { opacity: 0 } : { opacity: 0, y: 16 }
              }
              animate={{ opacity: 1, y: 0 }}
              exit={
                prefersReducedMotion ? { opacity: 0 } : { opacity: 0, y: 16 }
              }
              transition={{ duration: 0.18 }}
              className="sticky bottom-4 z-40 mt-6"
            >
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-primary/25 bg-card/95 px-4 py-3 shadow-lg backdrop-blur-md">
                <div className="flex items-center gap-2 text-xs text-muted-foreground">
                  <span
                    className="size-2 shrink-0 rounded-full bg-primary"
                    aria-hidden="true"
                  />
                  <Trans>You have unsaved changes.</Trans>
                </div>

                <div className="ml-auto flex items-center gap-2">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-9 gap-1.5 text-xs"
                    disabled={isPending}
                    onClick={handleDiscard}
                  >
                    <RotateCcw className="size-3.5" aria-hidden="true" />
                    <Trans context="form action">Discard</Trans>
                  </Button>

                  <Button
                    type="submit"
                    size="sm"
                    className="h-9 gap-2 px-4 text-xs font-semibold"
                    disabled={isPending}
                  >
                    {isPending ? (
                      <Loader2
                        className="size-3.5 animate-spin"
                        aria-hidden="true"
                      />
                    ) : (
                      <Save className="size-3.5" aria-hidden="true" />
                    )}
                    {isPending ? (
                      <Trans>Saving...</Trans>
                    ) : (
                      <Trans>Save Changes</Trans>
                    )}
                  </Button>
                </div>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </form>
    </Form>
  );
}
