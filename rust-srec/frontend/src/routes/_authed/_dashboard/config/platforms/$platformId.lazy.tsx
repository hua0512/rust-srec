import { createLazyFileRoute } from '@tanstack/react-router';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import { invalidateCredentialQueries } from '@/api/credential-profiles';
import { invalidateLintReport } from '@/components/pipeline/review/use-lint-report';
import { updatePlatformConfig } from '@/server/functions';
import { platformConfigQueryOptions } from '@/api/platform-configs';
import { toast } from 'sonner';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  PlatformEditor,
  EditPlatformFormValues,
} from '@/components/config/platforms/platform-editor';
import { Skeleton } from '@/components/ui/skeleton';
import { DetailLoadError } from '@/components/shared/detail-page';
import { SettingsCardSkeleton } from '@/components/config/settings-card-skeleton';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/config/platforms/$platformId',
)({
  component: EditPlatformPage,
});

function EditPlatformPage() {
  const { platformId } = Route.useParams();
  const { stage } = Route.useSearch();
  const queryClient = useQueryClient();
  const { i18n } = useLingui();

  const {
    data: platform,
    isLoading,
    error,
  } = useQuery(platformConfigQueryOptions(platformId));

  const updateMutation = useMutation({
    mutationFn: ({
      values,
      name,
    }: {
      values: EditPlatformFormValues;
      name: string;
    }) =>
      updatePlatformConfig({
        data: {
          id: platformId,
          data: { ...values, id: platformId, name },
        },
      }),
    onSuccess: (saved) => {
      toast.success(i18n._(msg`Platform configuration updated successfully`));
      queryClient.setQueryData(
        queryKeys.platformConfigs.detail(platformId),
        saved,
      );
      void queryClient.invalidateQueries({
        queryKey: queryKeys.platformConfigs.all,
      });
      // The form also saves the platform's account selection, which every
      // scope on the platform inherits.
      void invalidateCredentialQueries(queryClient, platformId);
      void invalidateLintReport(queryClient);
    },
    onError: (error) =>
      toast.error(i18n._(msg`Failed to update platform: ${error.message}`)),
  });

  if (isLoading) {
    return (
      <div className="space-y-6">
        <div className="flex gap-2">
          {[1, 2, 3, 4, 5].map((i) => (
            <Skeleton key={i} className="h-10 w-32 rounded-lg" />
          ))}
        </div>
        {/* `defaultTab="general"` opens on `GeneralTab`'s single card: three timing fields in a
            `sm:grid-cols-2` grid, so two rows. */}
        <SettingsCardSkeleton sections={[2]} />
      </div>
    );
  }

  if (error || !platform) {
    return (
      <DetailLoadError
        title={<Trans>Error loading platform</Trans>}
        error={error}
        notFound={<Trans>Platform not found</Trans>}
        back={{
          to: '/config/platforms',
          label: <Trans>Back to platforms</Trans>,
        }}
      />
    );
  }

  return (
    <PlatformEditor
      platform={platform}
      pipelineStage={stage}
      onSubmit={(values, onSaved) =>
        updateMutation.mutate(
          { values, name: platform.name },
          { onSuccess: onSaved },
        )
      }
      isUpdating={updateMutation.isPending}
    />
  );
}
