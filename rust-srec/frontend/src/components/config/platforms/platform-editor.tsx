import type { Stage } from '@/api/schemas';
import { useMemo } from 'react';
import { useForm, useWatch, type Control } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { motion } from 'motion/react';
import { toast } from 'sonner';
import { Form } from '@/components/ui/form';
import { useQuery } from '@tanstack/react-query';

import { BellRing, Boxes } from 'lucide-react';
import {
  SettingsEditorActions,
  SettingsIdBadge,
} from '@/components/config/settings-card';
import { Callout } from '@/components/shared/callout';
import { PlatformConfigFormSchema, PlatformConfigSchema } from '@/api/schemas';
import { platformOptionsFormValue } from './platform-options-value';
import { PlatformSpecificTab } from './tabs/platform-specific-tab';
import {
  getPlatformColor,
  getPlatformIcon,
} from '@/components/pipeline/constants';
import { formatPlatformName } from '@/lib/platform';
import { SharedConfigEditor } from '../shared-config-editor';
import type { RecordDanmuLayer } from '../shared/use-effective-record-danmu';
import type { PipelineInheritLayer } from '../shared/use-effective-pipelines';

/** A platform that leaves Record Danmu unset takes the global value. */
const RECORD_DANMU_FROM_GLOBAL: readonly RecordDanmuLayer[] = [
  { kind: 'global' },
];
const PIPELINE_FROM_GLOBAL: readonly PipelineInheritLayer[] = [
  { kind: 'global' },
];
import type { ProxyRouteInherit } from '../shared/proxy-route-picker';
import { danmuStatisticsFormValue } from '../shared/danmu-statistics-value';
import { INHERIT_ROUTE } from '@/api/schemas/proxies';
import type { CredentialOwner } from '@/api/schemas/credential-profiles';
import { enginesQueryOptions } from '@/api/engines';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { useFormRecordSync } from '@/hooks/use-form-record-sync';
import { useGoBack } from '@/hooks/use-go-back';

const EditPlatformSchema = PlatformConfigFormSchema.partial();
export type EditPlatformFormValues = z.infer<typeof EditPlatformSchema>;

/** A platform that inherits takes the global route. */
const GLOBAL_ROUTE: ProxyRouteInherit = {
  kind: 'scope',
  query: { scope_type: 'global' },
};

function BigoMonitoringNotice({
  control,
}: {
  control: Control<z.input<typeof EditPlatformSchema>>;
}) {
  const specific = useWatch({ control, name: 'platform_specific_config' }) as
    | { batch_detection?: boolean | null; notification_account?: string | null }
    | null
    | undefined;
  if (!specific?.batch_detection || !specific.notification_account) {
    return null;
  }
  return (
    <Callout tone="info" icon={BellRing}>
      <Trans>
        Bigo live notifications are enabled, so routine checks of offline
        streamers are handled by push with a 10-minute safety check. Streamer
        Check only applies to fallback polling or streamers with Batch Detection
        turned off; Offline Check and Offline Detection Count still confirm
        stream ends.
      </Trans>
    </Callout>
  );
}

function toPlatformFormValues(
  platform: z.infer<typeof PlatformConfigSchema>,
): z.input<typeof EditPlatformSchema> {
  return {
    record_danmu: platform.record_danmu,
    danmu_statistics: danmuStatisticsFormValue(platform.danmu_statistics),
    credential_selection: platform.credential_selection ?? undefined,
    platform_specific_config: platformOptionsFormValue(
      platform.name,
      platform.platform_specific_config,
      { includeDisplayDefaults: true },
    ),
    proxy_route: platform.proxy_route ?? INHERIT_ROUTE,
    output_folder: platform.output_folder,
    output_filename_template: platform.output_filename_template,
    download_engine: platform.download_engine,
    extractor: platform.extractor,
    stream_selection_config: platform.stream_selection_config,
    output_file_format: platform.output_file_format,
    min_segment_size_bytes: platform.min_segment_size_bytes,
    max_download_duration_secs: platform.max_download_duration_secs,
    max_part_size_bytes: platform.max_part_size_bytes,
    download_retry_policy: platform.download_retry_policy,
    pipeline: platform.pipeline,
    session_complete_pipeline: platform.session_complete_pipeline,
    paired_segment_pipeline: platform.paired_segment_pipeline,
    streamer_check_delay_ms: platform.streamer_check_delay_ms,
    offline_check_count: platform.offline_check_count,
    offline_check_delay_ms: platform.offline_check_delay_ms,
  };
}

interface PlatformEditorProps {
  platform: z.infer<typeof PlatformConfigSchema>;
  onSubmit: (
    data: EditPlatformFormValues,
    onSaved?: (saved: z.infer<typeof PlatformConfigSchema>) => void,
  ) => void;
  isUpdating: boolean;
  /** See `SharedConfigEditorProps.pipelineStage`. */
  pipelineStage?: Stage;
}

export function PlatformEditor({
  platform,
  onSubmit,
  isUpdating,
  pipelineStage,
}: PlatformEditorProps) {
  const { i18n } = useLingui();
  const goBack = useGoBack('/config/platforms');
  const { data: engines = [] } = useQuery(enginesQueryOptions);

  const defaultValues = useMemo(
    () => toPlatformFormValues(platform),
    [platform],
  );
  const form = useForm({
    resolver: zodResolver(EditPlatformSchema),
    defaultValues,
  });
  useFormRecordSync(form, platform.id, defaultValues);

  const handleSubmit = (values: EditPlatformFormValues) => {
    onSubmit(values, (saved) => {
      form.reset(toPlatformFormValues(saved));
    });
  };

  // The invalid field can be on a tab that is not open.
  const onInvalid = () => {
    toast.error(i18n._(msg`Please fix validation errors`));
  };

  const Icon = getPlatformIcon(platform.name);
  const colorClass = getPlatformColor(platform.name);

  // Memoized because the shared editor forwards it to a memoized card, which would otherwise
  // re-render for a new object of the same contents.
  const credentialScope = useMemo(
    (): CredentialOwner => ({ type: 'platform', platform_id: platform.id }),
    [platform.id],
  );
  const credentialPlatform = useMemo(
    () => ({ id: platform.id, name: platform.name }),
    [platform.id, platform.name],
  );
  const monitoringNotice = useMemo(
    () =>
      platform.name.toLowerCase() === 'bigo' ? (
        <BigoMonitoringNotice control={form.control} />
      ) : undefined,
    [platform.name, form.control],
  );

  return (
    <Form {...form}>
      <UnsavedChangesGuard when={form.formState.isDirty && !isUpdating} />
      <form onSubmit={form.handleSubmit(handleSubmit, onInvalid)}>
        <motion.div
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.25 }}
        >
          <SharedConfigEditor
            form={form}
            pipelineStage={pipelineStage}
            heroHeader={{
              title: formatPlatformName(platform.name),
              description: (
                <Trans>
                  Platform defaults inherited by streamers on this platform
                  unless overridden.
                </Trans>
              ),
              icon: Icon,
              iconColor: '',
              iconBgColor: colorClass,
              badge: <SettingsIdBadge id={platform.id} />,
              action: (
                <SettingsEditorActions
                  onBack={() => goBack()}
                  isSaving={isUpdating}
                />
              ),
            }}
            paths={{
              streamSelection: 'stream_selection_config',
              credentialSelection: 'credential_selection',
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
            credentialScope={credentialScope}
            credentialPlatform={credentialPlatform}
            engines={engines}
            extraTabs={[
              {
                value: 'specific',
                label: (
                  <span className="font-medium">
                    <Trans>Specific</Trans>
                  </span>
                ),
                icon: Boxes,
                errorPaths: ['platform_specific_config'],
                content: (
                  <PlatformSpecificTab
                    form={form}
                    platformName={platform.name}
                    platformId={platform.id}
                  />
                ),
              },
            ]}
            defaultTab="specific"
            proxyInherit={GLOBAL_ROUTE}
            danmuUnsupported={platform.danmu_supported === false}
            recordDanmuInherits={RECORD_DANMU_FROM_GLOBAL}
            pipelineInherits={PIPELINE_FROM_GLOBAL}
            pipelineScope="platform"
            monitoringNotice={monitoringNotice}
            configMode="object"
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
      </form>
    </Form>
  );
}
