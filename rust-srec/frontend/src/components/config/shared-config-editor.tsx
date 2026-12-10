import { motion } from 'motion/react';
import { memo, useCallback, useMemo, useState, type ReactNode } from 'react';
import {
  get,
  useFormState,
  type Control,
  type FieldValues,
  type Path,
  type UseFormReturn,
} from 'react-hook-form';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../ui/tabs';
import {
  SETTINGS_DOCKED_TAB_TRIGGER_CLASS,
  SETTINGS_DOCKED_TABS_FOOTER_CLASS,
  SETTINGS_DOCKED_TABS_LIST_CLASS,
  SettingsCard,
  type SettingsCardProps,
} from '@/components/config/settings-card';
import type { EngineConfig, Stage } from '@/api/schemas';
import { Trans } from '@lingui/react/macro';
import {
  Filter,
  FolderOutput,
  Layers,
  Network,
  MessageSquare,
  Shield,
  Workflow,
} from 'lucide-react';
import { StreamSelectionTab } from './shared/stream-selection-tab';
import { LimitsCard } from './shared/limits-card';
import { OutputSettingsCard } from './shared/output-settings-card';
import { RecordDanmuCard } from './shared/record-danmu-card';
import { DanmuStatisticsCard } from './shared/danmu-statistics-card';
import { MonitoringCheckCard } from './shared/monitoring-check-card';
import { PipelineTabsSection } from './shared/pipeline-tabs-section';
import { NetworkSettingsCard } from './shared/network-settings-card';
import {
  ProxyRouteCard,
  type ProxyRouteInherit,
} from './shared/proxy-route-picker';
import { configPath } from './shared/form-path';
import type { RecordDanmuLayer } from './shared/use-effective-record-danmu';
import type { PipelineInheritLayer } from './shared/use-effective-pipelines';
import type { PipelineScopeKind } from './shared/pipeline-scope-strip';
import type {
  CredentialOwner,
  CredentialPlatform,
} from '@/api/schemas/credential-profiles';

export interface SharedConfigPaths<T extends FieldValues> {
  streamSelection: Path<T>;
  credentialSelection?: Path<T>;
  // The scope's `proxy_route`. Omit to leave out the Proxy tab.
  proxyRoute?: Path<T>;
  retryPolicy: Path<T>;
  // Output settings base path (folder, template, format, engine)
  output: string;
  // Limit settings base path (duration, sizes)
  limits: string;
  // Danmu settings base path (record_danmu)
  danmu: string;
  // Danmu statistics base path. Omit to skip the card for a layer that statistics are not resolved
  // from.
  danmuStatistics?: string;
  pipeline: Path<T>;
  sessionCompletePipeline?: Path<T>;
  pairedSegmentPipeline?: Path<T>;
  // Per-platform / per-template / per-streamer overrides for live polling and
  // offline-confirmation cadence. Omit to skip the card entirely.
  monitoring?: string;
}

type ConfigTabType =
  | 'filters'
  | 'output'
  | 'network'
  | 'proxy'
  | 'danmu'
  | 'pipeline';

export interface ExtraTab {
  value: string;
  label: React.ReactNode;
  icon?: React.ElementType;
  content: React.ReactNode;
  /** Form paths inside this tab whose validation errors light up an error dot on the trigger. */
  errorPaths?: readonly string[];
}

export interface SharedConfigEditorProps<T extends FieldValues> {
  form: UseFormReturn<T>;
  paths: SharedConfigPaths<T>;
  engines?: EngineConfig[];
  availableTabs?: ConfigTabType[];
  defaultTab?: string;
  extraTabs?: ExtraTab[];
  /** What inheriting the proxy route means here; omit for a scope that cannot inherit. */
  proxyInherit?: ProxyRouteInherit;
  // Mode for stream selection, retry policy, etc.
  configMode?: 'json' | 'object';
  /** The saved configuration whose account selection the form edits; keep it memoized. */
  credentialScope?: CredentialOwner;
  /** The platform the credential selection applies to; keep it memoized. */
  credentialPlatform?: CredentialPlatform;
  /**
   * The platform is known to have no danmu support. Leave unset where the platform is unknown
   * (templates, or a streamer URL still being detected).
   */
  danmuUnsupported?: boolean;
  /**
   * Layers Record Danmu is inherited from, most specific first; keep it memoized. Lets the
   * pipeline tab warn when "Part + chat ready" has steps but chat is never recorded.
   */
  recordDanmuInherits?: readonly RecordDanmuLayer[];
  /**
   * Layers pipeline stages inherit from, most specific first; keep it memoized. Lets the
   * lifecycle canvas show inherited steps and where they come from.
   */
  pipelineInherits?: readonly PipelineInheritLayer[];
  /**
   * Opens the post-processing tab at this stage, as a link asked for. Only a page's top-level
   * editor passes it.
   */
  pipelineStage?: Stage;
  /** Saved streamer ID; enables dry-run post-processing preview against past recordings. */
  streamerId?: string;
  /** Configuration layer being edited; shows precedence context in the Pipeline tab. */
  pipelineScope?: PipelineScopeKind;
  /** Optional contextual notice shown inside the Monitoring card. */
  monitoringNotice?: ReactNode;
  /**
   * When provided, renders a hero `SettingsCard` with the tabs docked in its
   * footer (matching Global Settings) instead of a standalone floating tab bar.
   */
  heroHeader?: Omit<SettingsCardProps, 'children' | 'footer'>;
}

const tabContentVariants = {
  hidden: { opacity: 0, y: 10, scale: 0.98 },
  visible: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: {
      duration: 0.3,
      ease: 'easeOut' as const,
      staggerChildren: 0.1,
    },
  },
  exit: { opacity: 0, y: -10, scale: 0.98, transition: { duration: 0.2 } },
};

const STANDALONE_TAB_TRIGGER_CLASS =
  'gap-1.5 sm:gap-2 px-3 sm:px-4 py-2 sm:py-2.5 h-9 sm:h-10 data-[state=active]:bg-background data-[state=active]:text-foreground rounded-xl transition-all shrink-0 cursor-pointer';

const ConfigTabTrigger = memo(function ConfigTabTrigger({
  control,
  value,
  errorPaths,
  docked,
  children,
}: {
  control: Control<FieldValues>;
  value: string;
  errorPaths?: readonly string[];
  docked: boolean;
  children: ReactNode;
}) {
  const { errors } = useFormState({ control });
  const hasError =
    errorPaths !== undefined &&
    errorPaths.some((path) => Boolean(get(errors, path)));

  return (
    <TabsTrigger
      value={value}
      aria-invalid={hasError || undefined}
      className={
        docked
          ? SETTINGS_DOCKED_TAB_TRIGGER_CLASS
          : STANDALONE_TAB_TRIGGER_CLASS
      }
    >
      {children}
      {hasError && (
        <span
          className="size-1.5 rounded-full bg-destructive shrink-0"
          aria-hidden="true"
        />
      )}
    </TabsTrigger>
  );
});

export function SharedConfigEditor<T extends FieldValues>({
  form,
  paths,
  engines,
  availableTabs = [
    'filters',
    'output',
    'network',
    'proxy',
    'danmu',
    'pipeline',
  ],
  defaultTab = 'filters',
  extraTabs = [],
  proxyInherit,
  configMode = 'object',
  credentialScope,
  credentialPlatform,
  danmuUnsupported,
  recordDanmuInherits,
  pipelineInherits,
  pipelineStage,
  streamerId,
  pipelineScope,
  monitoringNotice,
  heroHeader,
}: SharedConfigEditorProps<T>) {
  // Held here because the tab content remounts on re-entry: once shown, a linked stage is not
  // applied again.
  const [linkedStage, setLinkedStage] = useState(pipelineStage);
  const clearLinkedStage = useCallback(() => setLinkedStage(undefined), []);
  const showTab = (tab: ConfigTabType) =>
    availableTabs.includes(tab) &&
    (tab !== 'proxy' || paths.proxyRoute !== undefined);

  const recordDanmu = useMemo(
    () =>
      recordDanmuInherits && {
        field: configPath<T>(paths.danmu, 'record_danmu'),
        inherits: recordDanmuInherits,
      },
    [paths.danmu, recordDanmuInherits],
  );

  // `NetworkSettingsCard` is memoized, so a fresh object here would re-render it on every
  // render of this editor.
  const networkPaths = useMemo(
    () => ({
      retryPolicy: paths.retryPolicy,
      credentialSelection: paths.credentialSelection,
    }),
    [paths.retryPolicy, paths.credentialSelection],
  );

  const tabErrorPaths = useMemo(() => {
    const base = (prefix: string, field: string) =>
      configPath<T>(prefix === '' ? undefined : prefix, field);
    return {
      filters: [paths.streamSelection],
      output: [
        base(paths.output, 'output_folder'),
        base(paths.output, 'output_filename_template'),
        base(paths.output, 'output_file_format'),
        base(paths.output, 'download_engine'),
        base(paths.output, 'extractor'),
        base(paths.limits, 'min_segment_size_bytes'),
        base(paths.limits, 'max_download_duration_secs'),
        base(paths.limits, 'max_part_size_bytes'),
      ],
      network: [
        paths.retryPolicy,
        ...(paths.credentialSelection ? [paths.credentialSelection] : []),
        ...(paths.monitoring !== undefined
          ? [
              base(paths.monitoring, 'streamer_check_delay_ms'),
              base(paths.monitoring, 'offline_check_delay_ms'),
              base(paths.monitoring, 'offline_check_count'),
            ]
          : []),
      ],
      proxy: paths.proxyRoute ? [paths.proxyRoute] : [],
      danmu: [
        base(paths.danmu, 'record_danmu'),
        ...(paths.danmuStatistics !== undefined
          ? [base(paths.danmuStatistics, 'danmu_statistics')]
          : []),
      ],
      pipeline: [
        paths.pipeline,
        ...(paths.sessionCompletePipeline
          ? [paths.sessionCompletePipeline]
          : []),
        ...(paths.pairedSegmentPipeline ? [paths.pairedSegmentPipeline] : []),
      ],
    };
  }, [
    paths.credentialSelection,
    paths.danmu,
    paths.danmuStatistics,
    paths.limits,
    paths.monitoring,
    paths.output,
    paths.pairedSegmentPipeline,
    paths.pipeline,
    paths.proxyRoute,
    paths.retryPolicy,
    paths.sessionCompletePipeline,
    paths.streamSelection,
  ]);

  const formControl = form.control as unknown as Control<FieldValues>;
  const docked = heroHeader !== undefined;

  const tabTriggers = (
    <>
      {extraTabs.map((tab) => (
        <ConfigTabTrigger
          key={tab.value}
          control={formControl}
          value={tab.value}
          errorPaths={tab.errorPaths}
          docked={docked}
        >
          {tab.icon && (
            <tab.icon
              className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
              aria-hidden="true"
            />
          )}
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            {tab.label}
          </span>
        </ConfigTabTrigger>
      ))}
      {showTab('filters') && (
        <ConfigTabTrigger
          control={formControl}
          value="filters"
          errorPaths={tabErrorPaths.filters}
          docked={docked}
        >
          <Filter
            className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
            aria-hidden="true"
          />
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            <Trans>Filters</Trans>
          </span>
        </ConfigTabTrigger>
      )}
      {showTab('output') && (
        <ConfigTabTrigger
          control={formControl}
          value="output"
          errorPaths={tabErrorPaths.output}
          docked={docked}
        >
          <FolderOutput
            className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
            aria-hidden="true"
          />
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            <Trans>Output</Trans>
          </span>
        </ConfigTabTrigger>
      )}
      {showTab('network') && (
        <ConfigTabTrigger
          control={formControl}
          value="network"
          errorPaths={tabErrorPaths.network}
          docked={docked}
        >
          <Network
            className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
            aria-hidden="true"
          />
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            <Trans>Network</Trans>
          </span>
        </ConfigTabTrigger>
      )}
      {showTab('proxy') && (
        <ConfigTabTrigger
          control={formControl}
          value="proxy"
          errorPaths={tabErrorPaths.proxy}
          docked={docked}
        >
          <Shield
            className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
            aria-hidden="true"
          />
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            <Trans>Proxy</Trans>
          </span>
        </ConfigTabTrigger>
      )}
      {showTab('danmu') && (
        <ConfigTabTrigger
          control={formControl}
          value="danmu"
          errorPaths={tabErrorPaths.danmu}
          docked={docked}
        >
          <MessageSquare
            className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
            aria-hidden="true"
          />
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            <Trans>Danmu</Trans>
          </span>
        </ConfigTabTrigger>
      )}
      {showTab('pipeline') && (
        <ConfigTabTrigger
          control={formControl}
          value="pipeline"
          errorPaths={tabErrorPaths.pipeline}
          docked={docked}
        >
          <Workflow
            className="w-3.5 h-3.5 sm:w-4 sm:h-4 shrink-0"
            aria-hidden="true"
          />
          <span className={docked ? undefined : 'text-xs sm:text-sm'}>
            <Trans>Pipeline</Trans>
          </span>
        </ConfigTabTrigger>
      )}
    </>
  );

  return (
    <Tabs
      defaultValue={
        pipelineStage && showTab('pipeline') ? 'pipeline' : defaultTab
      }
      className={docked ? 'w-full gap-6' : 'w-full'}
    >
      {heroHeader ? (
        <SettingsCard
          tone="hero"
          {...heroHeader}
          footer={
            <div className={SETTINGS_DOCKED_TABS_FOOTER_CLASS}>
              <TabsList className={SETTINGS_DOCKED_TABS_LIST_CLASS}>
                {tabTriggers}
              </TabsList>
            </div>
          }
        />
      ) : (
        <div className="bg-muted/50 p-1 rounded-2xl backdrop-blur-sm border border-border/50 flex w-full relative group">
          <TabsList className="h-auto border-none bg-transparent p-0 py-0.5 gap-1 flex w-full overflow-x-auto no-scrollbar justify-start scroll-smooth">
            {tabTriggers}
          </TabsList>
        </div>
      )}

      <div className={docked ? undefined : 'mt-6'}>
        {extraTabs.map((tab) => (
          <TabsContent
            key={tab.value}
            value={tab.value}
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
            >
              {tab.content}
            </motion.div>
          </TabsContent>
        ))}

        {showTab('filters') && (
          <TabsContent
            value="filters"
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
              className="space-y-6"
            >
              <StreamSelectionTab
                form={form}
                fieldName={paths.streamSelection}
                mode={configMode}
              />
            </motion.div>
          </TabsContent>
        )}

        {showTab('output') && (
          <TabsContent
            value="output"
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
              className="space-y-6"
            >
              <OutputSettingsCard
                form={form}
                basePath={paths.output === '' ? undefined : paths.output}
                engines={engines}
              />
              <LimitsCard
                form={form}
                basePath={paths.limits === '' ? undefined : paths.limits}
              />
            </motion.div>
          </TabsContent>
        )}

        {showTab('network') && (
          <TabsContent
            value="network"
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
              className="space-y-6"
            >
              <NetworkSettingsCard
                form={form}
                paths={networkPaths}
                configMode={configMode}
                credentialScope={credentialScope}
                credentialPlatform={credentialPlatform}
              />
              {paths.monitoring !== undefined && (
                <MonitoringCheckCard
                  form={form}
                  basePath={
                    paths.monitoring === '' ? undefined : paths.monitoring
                  }
                  notice={monitoringNotice}
                />
              )}
            </motion.div>
          </TabsContent>
        )}

        {showTab('proxy') && (
          <TabsContent
            value="proxy"
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
            >
              {paths.proxyRoute && (
                <ProxyRouteCard<T>
                  name={paths.proxyRoute}
                  inherit={proxyInherit}
                  engines={engines}
                  enginePath={configPath<T>(
                    paths.output === '' ? undefined : paths.output,
                    'download_engine',
                  )}
                />
              )}
            </motion.div>
          </TabsContent>
        )}

        {showTab('danmu') && (
          <TabsContent
            value="danmu"
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
              className="space-y-6"
            >
              <RecordDanmuCard
                form={form}
                basePath={paths.danmu === '' ? undefined : paths.danmu}
                danmuUnsupported={danmuUnsupported}
              />
              {paths.danmuStatistics !== undefined && (
                <DanmuStatisticsCard
                  form={form}
                  basePath={
                    paths.danmuStatistics === ''
                      ? undefined
                      : paths.danmuStatistics
                  }
                />
              )}
            </motion.div>
          </TabsContent>
        )}

        {showTab('pipeline') && (
          <TabsContent
            value="pipeline"
            className="mt-0 focus-visible:outline-none"
          >
            <motion.div
              variants={tabContentVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
              className="space-y-6"
            >
              <SettingsCard
                title={<Trans>Post-processing</Trans>}
                description={
                  <Trans>
                    Choose the actions to run at each recording stage.
                  </Trans>
                }
                icon={Layers}
                iconColor="text-orange-500"
                iconBgColor="bg-orange-500/10"
              >
                <PipelineTabsSection
                  form={form}
                  names={{
                    perSegment: paths.pipeline,
                    paired: paths.pairedSegmentPipeline,
                    session: paths.sessionCompletePipeline,
                  }}
                  mode={configMode}
                  danmuUnsupported={danmuUnsupported}
                  recordDanmu={recordDanmu}
                  pipelineInherits={pipelineInherits}
                  initialStage={linkedStage}
                  onInitialStageShown={clearLinkedStage}
                  streamerId={streamerId}
                  scope={pipelineScope}
                />
              </SettingsCard>
            </motion.div>
          </TabsContent>
        )}
      </div>
    </Tabs>
  );
}
