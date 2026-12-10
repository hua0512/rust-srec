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
import { SaveFab } from '@/components/shared/save-fab';
import { useQuery } from '@tanstack/react-query';
import { Settings, Server, LayoutTemplate } from 'lucide-react';
import {
  SettingsEditorActions,
  SettingsIdBadge,
} from '@/components/config/settings-card';
import { TemplateSchema, UpdateTemplateRequestSchema } from '@/api/schemas';
import { GeneralTab } from './tabs/general-tab';
import { EngineOverridesTab } from './tabs/engine-overrides-tab';
import { PlatformOverridesTab } from './tabs/platform-overrides-tab';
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
        className="pb-12 md:pb-0"
      >
        <motion.div
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.25 }}
        >
          <SharedConfigEditor
            form={form}
            pipelineStage={initialPlatform ? undefined : pipelineStage}
            heroHeader={{
              title:
                mode === 'create' ? (
                  <Trans>Create Template</Trans>
                ) : (
                  template?.name
                ),
              description: (
                <Trans>
                  Reusable recording, engine, and post-processing presets shared
                  across streamers.
                </Trans>
              ),
              icon: LayoutTemplate,
              badge:
                mode === 'edit' && template?.id ? (
                  <SettingsIdBadge id={template.id} />
                ) : undefined,
              action: (
                <SettingsEditorActions
                  onBack={() => goBack()}
                  isSaving={isSubmitting}
                  submitLabel={
                    mode === 'create' ? (
                      <Trans>Create</Trans>
                    ) : (
                      <Trans>Save Changes</Trans>
                    )
                  }
                />
              ),
            }}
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
