import type { Stage } from '@/api/schemas';
import { useEffect, useMemo } from 'react';
import { useForm, useWatch, type Control } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { motion } from 'motion/react';
import { Form } from '@/components/ui/form';
import { Button } from '@/components/ui/button';
import { useQuery } from '@tanstack/react-query';

import { BellRing, Boxes, Save, Loader2, ArrowLeft } from 'lucide-react';
import { Callout } from '@/components/shared/callout';
import {
  DOUYIN_CONFIG_DISPLAY_DEFAULTS,
  PlatformConfigFormSchema,
  PlatformConfigSchema,
} from '@/api/schemas';
import { PlatformSpecificTab } from './tabs/platform-specific-tab';
import { cn } from '@/lib/utils';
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

/**
 * Platform options to show for `platform`, with the extractor's own fallbacks filled in.
 *
 * This page edits the base layer rather than an override of it, so an option the stored
 * configuration leaves out is shown as what the extractor will do rather than as "off".
 * A platform that has never been saved stores no configuration at all, and its page
 * shows the same fallbacks.
 */
function displayedPlatformOptions(
  platform: z.infer<typeof PlatformConfigSchema>,
): z.infer<typeof PlatformConfigSchema>['platform_specific_config'] {
  const stored = platform.platform_specific_config;
  if (platform.name.toLowerCase() !== 'douyin') return stored;
  return { ...DOUYIN_CONFIG_DISPLAY_DEFAULTS, ...stored };
}

function toPlatformFormValues(
  platform: z.infer<typeof PlatformConfigSchema>,
): z.input<typeof EditPlatformSchema> {
  return {
    record_danmu: platform.record_danmu,
    danmu_statistics: danmuStatisticsFormValue(platform.danmu_statistics),
    credential_selection: platform.credential_selection ?? undefined,
    platform_specific_config: displayedPlatformOptions(platform),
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
  const goBack = useGoBack('/config/platforms');
  const { data: engines = [] } = useQuery(enginesQueryOptions);

  const form = useForm({
    resolver: zodResolver(EditPlatformSchema),
    defaultValues: toPlatformFormValues(platform),
  });
  const { reset } = form;

  // Reset form when platform data changes (e.g. after QR login re-fetch)
  useEffect(() => {
    reset(toPlatformFormValues(platform));
  }, [platform, reset]);

  const handleSubmit = (values: EditPlatformFormValues) => {
    onSubmit(values, (saved) => {
      // Reset explicitly from the server response: a save that leaves the stored
      // config unchanged keeps the same cached reference, so the effect above
      // would not run and the form would stay dirty.
      reset(toPlatformFormValues(saved));
    });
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
      <form
        onSubmit={form.handleSubmit(handleSubmit)}
        className="min-h-screen pb-20"
      >
        <motion.div
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.3 }}
          className="max-w-7xl mx-auto space-y-6 sm:space-y-8 px-4 sm:px-6 lg:px-8 py-4 sm:py-8"
        >
          {/* Header Section */}
          <div className="flex flex-col sm:flex-row sm:flex-wrap sm:items-center justify-between gap-6">
            <div className="flex min-w-0 items-center gap-4">
              <div
                className={cn(
                  'p-2.5 sm:p-3 rounded-2xl ring-1 ring-inset ring-black/5 dark:ring-white/10 shadow-sm shrink-0',
                  colorClass,
                )}
              >
                <Icon className="w-6 h-6 sm:w-8 sm:h-8" />
              </div>
              <div className="min-w-0 space-y-1">
                <h1 className="text-2xl sm:text-3xl font-bold tracking-tight truncate">
                  {formatPlatformName(platform.name)}
                </h1>
                <p className="text-muted-foreground text-sm flex items-center gap-2">
                  <span className="inline-flex min-w-0 max-w-full items-center gap-1.5 px-2 py-0.5 rounded-full bg-accent/50 text-xs font-medium border border-border/50">
                    <span className="opacity-60">ID:</span>{' '}
                    <span className="min-w-0 font-mono truncate max-w-[120px] sm:max-w-none">
                      {platform.id}
                    </span>
                  </span>
                </p>
              </div>
            </div>
            <div className="flex flex-col-reverse sm:flex-row gap-3 sm:gap-2">
              <Button
                type="button"
                variant="outline"
                onClick={() => goBack()}
                className="gap-2 h-11 sm:h-10 order-2 sm:order-1"
              >
                <ArrowLeft className="w-4 h-4" />
                <Trans>Back</Trans>
              </Button>
              <Button
                type="submit"
                disabled={isUpdating}
                className={cn(
                  'min-w-full sm:min-w-[140px] gap-2 shadow-lg shadow-primary/20 transition-all hover:scale-[1.02] active:scale-95 h-11 sm:h-10 order-1 sm:order-2',
                  isUpdating && 'opacity-80',
                )}
              >
                {isUpdating ? (
                  <Loader2 className="w-4 h-4 animate-spin" />
                ) : (
                  <Save className="w-4 h-4" />
                )}
                {isUpdating ? (
                  <Trans>Saving...</Trans>
                ) : (
                  <Trans>Save Changes</Trans>
                )}
              </Button>
            </div>
          </div>

          {/* Tabs Section */}
          <SharedConfigEditor
            form={form}
            pipelineStage={pipelineStage}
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
