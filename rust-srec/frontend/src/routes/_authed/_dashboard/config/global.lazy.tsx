import { createLazyFileRoute } from '@tanstack/react-router';
import { zodResolver } from '@hookform/resolvers/zod';
import { motion } from 'motion/react';
import { queryKeys } from '@/api/query-keys';
import { GlobalConfigFormSchema } from '@/api/schemas';
import { getGlobalConfig, updateGlobalConfig } from '@/server/functions';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Form } from '@/components/ui/form';
import { toast } from 'sonner';
import { z } from 'zod';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Skeleton } from '@/components/ui/skeleton';
import { useForm } from 'react-hook-form';
import {
  useMemo,
  useCallback,
  lazy,
  Suspense,
  ComponentType,
  ReactNode,
} from 'react';
import { SettingsCardSkeleton } from '@/components/config/settings-card-skeleton';
import { containerVariants, itemVariants } from '@/lib/animation';
import { cn } from '@/lib/utils';
import { SaveFab } from '@/components/shared/save-fab';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { danmuStatisticsFormValue } from '@/components/config/shared/danmu-statistics-value';
import { invalidateLintReport } from '@/components/pipeline/review/use-lint-report';

const FileConfigCard = lazy(() =>
  import('@/components/config/global/file-config-card').then((m) => ({
    default: m.FileConfigCard,
  })),
);
const ResourceLimitsCard = lazy(() =>
  import('@/components/config/global/resource-limits-card').then((m) => ({
    default: m.ResourceLimitsCard,
  })),
);
const ConcurrencyCard = lazy(() =>
  import('@/components/config/global/concurrency-card').then((m) => ({
    default: m.ConcurrencyCard,
  })),
);
const NetworkSystemCard = lazy(() =>
  import('@/components/config/global/network-system-card').then((m) => ({
    default: m.NetworkSystemCard,
  })),
);
const RetentionCard = lazy(() =>
  import('@/components/config/global/retention-card').then((m) => ({
    default: m.RetentionCard,
  })),
);
const GlobalDanmuStatisticsCard = lazy(() =>
  import('@/components/config/global/danmu-statistics-card').then((m) => ({
    default: m.GlobalDanmuStatisticsCard,
  })),
);
const PipelineConfigCard = lazy(() =>
  import('@/components/config/global/pipeline-config-card').then((m) => ({
    default: m.PipelineConfigCard,
  })),
);

/**
 * The settings cards, in display order.
 *
 * Listed as data rather than five near-identical `Suspense`/`motion` blocks, which is what the
 * page previously carried — each differing only by an animation delay.
 *
 * `skeletonRows` describes each card's field rows per section at this page's two-column width,
 * where each card is wide enough for its `@md:grid-cols-2` grids to put two fields on one
 * row. Keep it in step with the card when fields are added, or the placeholder stops matching
 * what replaces it.
 */
const SECTIONS: {
  Card: ComponentType;
  wide?: boolean;
  skeletonRows: number[];
  skeletonBody?: ReactNode;
}[] = [
  { Card: FileConfigCard, skeletonRows: [5] },
  { Card: ResourceLimitsCard, skeletonRows: [3] },
  {
    Card: PipelineConfigCard,
    wide: true,
    skeletonRows: [],
    // Precedence strip, recipe bar, three lifecycle stage columns, and outcome footer.
    skeletonBody: (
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
    ),
  },
  { Card: ConcurrencyCard, skeletonRows: [3, 2, 1] },
  { Card: NetworkSystemCard, skeletonRows: [2, 2, 1] },
  { Card: RetentionCard, skeletonRows: [2] },
  // One switch row, a 2x2 numeric grid, then the ignored-words textarea.
  { Card: GlobalDanmuStatisticsCard, skeletonRows: [1, 2, 2, 1] },
];

/**
 * Two columns only once the page itself is wide enough for two cards side by side, whatever
 * the viewport: the app sidebar and the settings nav take a share a breakpoint cannot see.
 */
const SECTION_GRID = 'grid gap-6 @5xl:grid-cols-2 @5xl:gap-8';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/global')({
  component: GlobalConfigPage,
});

/**
 * The column span lives on the wrapper in both the loading and loaded paths, so the skeleton
 * renders at the same width as the card it stands in for.
 */
function CardSkeleton({
  skeletonRows,
  skeletonBody,
}: (typeof SECTIONS)[number]) {
  return (
    <SettingsCardSkeleton sections={skeletonRows}>
      {skeletonBody}
    </SettingsCardSkeleton>
  );
}

function GlobalConfigPage() {
  const { data: config, isLoading } = useQuery({
    queryKey: queryKeys.config.global(),
    queryFn: () => getGlobalConfig(),
  });

  if (isLoading || !config) {
    return (
      <div className="@container pb-32">
        <div className={SECTION_GRID}>
          {SECTIONS.map((section, i) => (
            <div
              key={i}
              className={cn('min-w-0', section.wide && '@5xl:col-span-2')}
            >
              <CardSkeleton {...section} />
            </div>
          ))}
        </div>
      </div>
    );
  }

  return <GlobalConfigForm config={config} />;
}

type GlobalConfig = z.infer<typeof GlobalConfigFormSchema>;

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

function GlobalConfigForm({ config }: { config: GlobalConfig }) {
  type GlobalConfigFormInput = z.input<typeof GlobalConfigFormSchema>;
  type GlobalConfigFormValues = z.output<typeof GlobalConfigFormSchema>;
  const queryClient = useQueryClient();
  const { i18n } = useLingui();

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

  const isDirty = form.formState.isDirty;
  const isPending = updateMutation.isPending;

  const onSubmit = useCallback(
    (data: GlobalConfigFormValues) => {
      updateMutation.mutate(data);
    },
    [updateMutation],
  );

  return (
    <Form {...form}>
      {/* Settings only take effect once saved, so leaving with edits in place
          would lose them silently. */}
      <UnsavedChangesGuard when={isDirty && !isPending} />
      <form
        id="global-config-form"
        onSubmit={form.handleSubmit(onSubmit)}
        className="@container pb-32"
      >
        <motion.div
          className={SECTION_GRID}
          variants={containerVariants}
          initial="hidden"
          animate="visible"
        >
          {SECTIONS.map((section, i) => (
            <motion.div
              key={i}
              variants={itemVariants}
              className={cn('min-w-0', section.wide && '@5xl:col-span-2')}
            >
              <Suspense fallback={<CardSkeleton {...section} />}>
                <section.Card />
              </Suspense>
            </motion.div>
          ))}
        </motion.div>

        <SaveFab isSaving={isPending} formId="global-config-form" />
      </form>
    </Form>
  );
}
