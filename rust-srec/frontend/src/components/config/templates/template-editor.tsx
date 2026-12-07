import type { Stage } from '@/api/schemas';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useForm, type Resolver } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { motion } from 'motion/react';
import { Form } from '@/components/ui/form';
import { Button } from '@/components/ui/button';
import { SaveFab } from '@/components/shared/save-fab';
import { useQuery } from '@tanstack/react-query';
import {
  Settings,
  Save,
  Loader2,
  Server,
  FileBox,
  ArrowLeft,
} from 'lucide-react';
import { TemplateSchema, UpdateTemplateRequestSchema } from '@/api/schemas';
import { GeneralTab } from './tabs/general-tab';
import { EngineOverridesTab } from './tabs/engine-overrides-tab';
import { PlatformOverridesTab } from './tabs/platform-overrides-tab';
import { cn } from '@/lib/utils';
import { danmuStatisticsFormValue } from '../shared/danmu-statistics-value';
import { platformOverridesFormValue } from '../platforms/platform-options-value';
import { SharedConfigEditor } from '../shared-config-editor';
import type { RecordDanmuLayer } from '../shared/use-effective-record-danmu';
import type { ProxyRouteInherit } from '../shared/proxy-route-picker';
import { INHERIT_ROUTE } from '@/api/schemas/proxies';
import { enginesQueryOptions } from '@/api/engines';
import { withEngineOverrideChecks } from './engine-override-checks';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { useGoBack } from '@/hooks/use-go-back';

export type TemplateFormValues = z.input<typeof UpdateTemplateRequestSchema>;

/** A template that inherits leaves each streamer on its own platform's route. */
const PER_PLATFORM: ProxyRouteInherit = { kind: 'per-platform' };
/**
 * A template that leaves Record Danmu unset takes each streamer's platform value, which differs
 * per streamer, so only the template's own value decides the warning.
 */
const RECORD_DANMU_PER_PLATFORM: readonly RecordDanmuLayer[] = [];

function toTemplateFormValues(
  template?: z.infer<typeof TemplateSchema>,
): TemplateFormValues {
  return template
    ? {
        name: template.name,
        output_folder: template.output_folder,
        output_filename_template: template.output_filename_template,
        output_file_format: template.output_file_format,
        min_segment_size_bytes: template.min_segment_size_bytes,
        max_download_duration_secs: template.max_download_duration_secs,
        max_part_size_bytes: template.max_part_size_bytes,
        record_danmu: template.record_danmu,
        danmu_statistics: danmuStatisticsFormValue(template.danmu_statistics),
        platform_overrides: platformOverridesFormValue(
          template.platform_overrides,
        ),
        download_retry_policy: template.download_retry_policy,
        download_engine: template.download_engine,
        extractor: template.extractor,
        engines_override: template.engines_override ?? undefined,
        proxy_route: template.proxy_route ?? INHERIT_ROUTE,
        stream_selection_config: template.stream_selection_config,
        pipeline: template.pipeline,
        session_complete_pipeline: template.session_complete_pipeline,
        paired_segment_pipeline: template.paired_segment_pipeline,
        streamer_check_delay_ms: template.streamer_check_delay_ms,
        offline_check_count: template.offline_check_count,
        offline_check_delay_ms: template.offline_check_delay_ms,
      }
    : {
        name: '',
        output_folder: null,
        output_filename_template: null,
        output_file_format: null,
        min_segment_size_bytes: null,
        max_download_duration_secs: null,
        max_part_size_bytes: null,
        record_danmu: null,
        danmu_statistics: danmuStatisticsFormValue(null),
        platform_overrides: null,
        download_retry_policy: null,
        download_engine: null,
        extractor: null,
        engines_override: undefined,
        proxy_route: INHERIT_ROUTE,
        stream_selection_config: null,
        pipeline: null,
        session_complete_pipeline: null,
        paired_segment_pipeline: null,
        streamer_check_delay_ms: null,
        offline_check_count: null,
        offline_check_delay_ms: null,
      };
}

interface TemplateEditorProps {
  template?: z.infer<typeof TemplateSchema>;
  onSubmit: (
    data: TemplateFormValues,
    onSaved?: (saved: z.infer<typeof TemplateSchema>) => void,
  ) => void;
  isSubmitting: boolean;
  mode: 'create' | 'edit';
  /** See `SharedConfigEditorProps.pipelineStage`. */
  pipelineStage?: Stage;
  /** Opens the per-platform overrides tab expanded on this platform, where its pipelines live. */
  initialPlatform?: string;
}

export function TemplateEditor({
  template,
  onSubmit,
  isSubmitting,
  mode,
  pipelineStage,
  initialPlatform,
}: TemplateEditorProps) {
  const { i18n } = useLingui();
  const goBack = useGoBack('/config/templates');
  // Held here because the Platforms tab remounts on re-entry: once shown, a linked platform
  // override is not auto-expanded or scrolled again.
  const [linkedPlatform, setLinkedPlatform] = useState(initialPlatform);
  const clearLinkedPlatform = useCallback(
    () => setLinkedPlatform(undefined),
    [],
  );
  const { data: engines = [] } = useQuery(enginesQueryOptions);
  // The resolver is created once; it reads the engines current at validation time.
  const enginesRef = useRef(engines);
  enginesRef.current = engines;
  const resolver = useMemo(
    () =>
      withEngineOverrideChecks(
        zodResolver(
          UpdateTemplateRequestSchema,
        ) as Resolver<TemplateFormValues>,
        () => enginesRef.current,
        () =>
          i18n._(
            msg`With the engine's settings, this records neither video nor audio`,
          ),
      ),
    [i18n],
  );

  const form = useForm<TemplateFormValues>({
    resolver,
    defaultValues: toTemplateFormValues(template),
  });
  const { reset } = form;

  // Reset form when template data changes (e.g. after QR login re-fetch)
  useEffect(() => {
    if (template) {
      reset(toTemplateFormValues(template));
    }
  }, [template, reset]);

  const handleSubmit = (data: TemplateFormValues) => {
    onSubmit(data, (saved) => {
      // Reset explicitly from the server response: a save that leaves the stored
      // template unchanged keeps the same cached reference, so the effect above
      // would not run and the form would stay dirty.
      reset(toTemplateFormValues(saved));
    });
  };

  return (
    <Form {...form}>
      <UnsavedChangesGuard when={form.formState.isDirty && !isSubmitting} />
      <form
        id="template-form"
        onSubmit={form.handleSubmit(handleSubmit)}
        className="min-h-screen pb-20"
      >
        <motion.div
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.3 }}
          className="max-w-8xl space-y-6 sm:space-y-8 px-3 sm:px-6 lg:px-8 py-4 sm:py-8"
        >
          {/* Header Section */}
          <div className="flex flex-col gap-6">
            <div className="flex flex-col sm:flex-row sm:flex-wrap sm:items-center justify-between gap-4">
              <div className="flex min-w-0 items-center gap-4">
                <div className="p-2 sm:p-3 rounded-2xl ring-1 ring-inset ring-black/5 dark:ring-white/10 shadow-sm bg-indigo-500/10 text-indigo-600 dark:text-indigo-400 shrink-0">
                  <FileBox className="w-6 h-6 sm:w-8 sm:h-8" />
                </div>
                <div className="space-y-1 min-w-0">
                  <h1 className="text-xl sm:text-3xl font-bold tracking-tight truncate">
                    {mode === 'create' ? (
                      <Trans>Create Template</Trans>
                    ) : (
                      template?.name
                    )}
                  </h1>
                  {mode === 'edit' && (
                    <p className="text-muted-foreground text-xs flex items-center gap-2">
                      <span className="inline-flex min-w-0 max-w-full items-center gap-1.5 px-2 py-0.5 rounded-full bg-accent/50 text-xs font-medium border border-border/50">
                        ID:{' '}
                        <span className="min-w-0 font-mono truncate max-w-[100px] sm:max-w-none">
                          {template?.id}
                        </span>
                      </span>
                    </p>
                  )}
                </div>
              </div>
              <div className="flex gap-2 w-full sm:w-auto">
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => goBack()}
                  className="gap-2 shrink-0 h-9 sm:h-10"
                >
                  <ArrowLeft className="w-4 h-4" />
                  <span className="hidden sm:inline">
                    <Trans>Back</Trans>
                  </span>
                  <span className="sm:hidden text-xs">
                    <Trans>Back</Trans>
                  </span>
                </Button>
                <Button
                  type="submit"
                  disabled={isSubmitting}
                  className={cn(
                    'flex-1 sm:min-w-[140px] gap-2 h-9 sm:h-10 shadow-lg shadow-primary/20 transition-all hover:scale-105 active:scale-95 text-xs sm:text-sm',
                    isSubmitting && 'opacity-80',
                  )}
                >
                  {isSubmitting ? (
                    <Loader2 className="w-4 h-4 animate-spin" />
                  ) : (
                    <Save className="w-4 h-4" />
                  )}
                  {isSubmitting ? (
                    <Trans>Saving...</Trans>
                  ) : mode === 'create' ? (
                    <Trans>Create</Trans>
                  ) : (
                    <Trans>Save Changes</Trans>
                  )}
                </Button>
              </div>
            </div>
          </div>
          <SharedConfigEditor
            form={form}
            pipelineStage={initialPlatform ? undefined : pipelineStage}
            paths={{
              streamSelection: 'stream_selection_config',
              proxyRoute: 'proxy_route',
              retryPolicy: 'download_retry_policy',
              output: '',
              limits: '',
              danmu: '',
              danmuStatistics: '',
              pipeline: 'pipeline',
              sessionCompletePipeline: 'session_complete_pipeline',
              pairedSegmentPipeline: 'paired_segment_pipeline',
              monitoring: '',
            }}
            engines={engines}
            proxyInherit={PER_PLATFORM}
            recordDanmuInherits={RECORD_DANMU_PER_PLATFORM}
            pipelineScope="template"
            configMode="object"
            extraTabs={[
              {
                value: 'general',
                label: (
                  <span className="font-medium">
                    <Trans>General</Trans>
                  </span>
                ),
                icon: Settings,
                errorPaths: ['name'],
                content: <GeneralTab form={form} />,
              },
              {
                value: 'engine-overrides',
                label: (
                  <span className="font-medium">
                    <Trans>Engines</Trans>
                  </span>
                ),
                icon: Server,
                errorPaths: ['engines_override'],
                content: <EngineOverridesTab form={form} />,
              },
              {
                value: 'platform-overrides',
                label: (
                  <span className="font-medium">
                    <Trans>Platforms</Trans>
                  </span>
                ),
                icon: Settings,
                errorPaths: ['platform_overrides'],
                content: (
                  <PlatformOverridesTab
                    form={form}
                    templateId={template?.id}
                    initialPlatform={linkedPlatform}
                    initialPlatformStage={
                      linkedPlatform ? pipelineStage : undefined
                    }
                    onInitialPlatformShown={clearLinkedPlatform}
                  />
                ),
              },
            ]}
            defaultTab={initialPlatform ? 'platform-overrides' : 'general'}
            availableTabs={[
              'filters',
              'output',
              'network',
              'proxy',
              'danmu',
              'pipeline',
            ]}
          />
        </motion.div>

        {/* Mobile only: on wider screens the header carries its own save button. */}
        <SaveFab
          isSaving={isSubmitting}
          formId="template-form"
          className="md:hidden"
        />
      </form>
    </Form>
  );
}
