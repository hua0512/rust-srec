import { createLazyFileRoute } from '@tanstack/react-router';
import { queryKeys } from '@/api/query-keys';
import { EngineEditor } from '@/components/config/engines/engine-editor';
import { SettingsCardSkeleton } from '@/components/config/settings-card-skeleton';
import { useQuery } from '@tanstack/react-query';
import { getEngine } from '@/server/functions';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import { Trans } from '@lingui/react/macro';
import { DetailLoadError } from '@/components/shared/detail-page';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/config/engines/$engineId',
)({
  component: EditEnginePage,
});

function EditEnginePage() {
  const { engineId } = Route.useParams();
  const { i18n } = useLingui();

  const {
    data: engine,
    isLoading,
    error,
  } = useQuery({
    queryKey: queryKeys.engines.detail(engineId),
    queryFn: () => getEngine({ data: engineId }),
  });

  if (isLoading) {
    return (
      <div className="space-y-6">
        <SettingsCardSkeleton tone="hero" sections={[]} />
        <SettingsCardSkeleton sections={[1]} />
        <SettingsCardSkeleton sections={[3]} />
      </div>
    );
  }

  if (error || !engine) {
    return (
      <DetailLoadError
        title={<Trans>Error loading engine</Trans>}
        error={error}
        notFound={<Trans>Engine not found</Trans>}
        back={{
          to: '/config/engines',
          label: <Trans>Back to engines</Trans>,
        }}
      />
    );
  }

  return (
    <EngineEditor
      engine={engine}
      onSuccess={() => {
        toast.success(i18n._(msg`Engine updated successfully`));
      }}
    />
  );
}
