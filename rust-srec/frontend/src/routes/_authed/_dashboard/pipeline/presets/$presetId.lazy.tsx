import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import { invalidateProxyQueries } from '@/api/proxies';
import { invalidatePipelineChecks } from '@/components/pipeline/review/use-lint-report';
import {
  cloneJobPreset,
  getJobPreset,
  updateJobPreset,
} from '@/server/functions/job';
import { useState } from 'react';
import { toast } from 'sonner';
import {
  StepInUseDialog,
  stepUsersFromConflict,
  type StepInUse,
} from '@/components/pipeline/step-in-use-dialog';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  PresetEditor,
  type PresetFormValues,
} from '@/components/pipeline/presets/preset-editor';
import { getJobPresetName } from '@/components/pipeline/presets/default-presets-i18n';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Skeleton } from '@/components/ui/skeleton';
import { DetailLoadError } from '@/components/shared/detail-page';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/pipeline/presets/$presetId',
)({
  component: EditPresetPage,
});

function EditPresetPage() {
  const { presetId } = Route.useParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { i18n } = useLingui();
  const [inUse, setInUse] = useState<StepInUse>();
  const [duplicateOpen, setDuplicateOpen] = useState(false);
  const [duplicateName, setDuplicateName] = useState('');

  const {
    data: preset,
    isLoading,
    error,
  } = useQuery({
    queryKey: queryKeys.jobPresets.detail(presetId),
    queryFn: () => getJobPreset({ data: presetId }),
  });

  const duplicateMutation = useMutation({
    mutationFn: cloneJobPreset,
    onSuccess: (cloned) => {
      toast.success(i18n._(msg`Preset cloned successfully`));
      void invalidateProxyQueries(queryClient);
      void invalidatePipelineChecks(queryClient);
      setDuplicateOpen(false);
      setDuplicateName('');
      void navigate({
        to: '/pipeline/presets/$presetId',
        params: { presetId: cloned.id },
      });
    },
    onError: (err) =>
      toast.error(i18n._(msg`Failed to clone preset: ${err.message}`)),
  });

  const handleOpenDuplicate = () => {
    if (!preset) return;
    setDuplicateName(`${preset.name}_custom`);
    setDuplicateOpen(true);
  };

  const handleConfirmDuplicate = () => {
    if (!preset || !duplicateName.trim()) return;
    duplicateMutation.mutate({
      data: { id: preset.id, new_name: duplicateName.trim() },
    });
  };

  const updateMutation = useMutation({
    mutationFn: updateJobPreset,
    onSuccess: () => {
      toast.success(i18n._(msg`Preset updated successfully`));
      // Saved proxies count the upload steps that choose them.
      void invalidateProxyQueries(queryClient);
      void invalidatePipelineChecks(queryClient);
      void navigate({ to: '/pipeline/presets' });
    },
    onError: (error) => {
      // Saving refuses only a rename while pipelines name the preset.
      const users = stepUsersFromConflict(error);
      if (users && preset) {
        setInUse({
          change: 'rename',
          step: 'preset',
          name: preset.name,
          users,
        });
        return;
      }
      toast.error(i18n._(msg`Failed to update preset: ${error.message}`));
    },
  });

  const onSubmit = (data: PresetFormValues) => {
    updateMutation.mutate({ data });
  };

  if (isLoading) {
    return (
      <div className="space-y-6 max-w-6xl mx-auto p-6 md:p-10">
        <div className="flex flex-col gap-4">
          <Skeleton className="h-10 w-1/3" />
          <Skeleton className="h-6 w-1/2" />
        </div>
        {/* Mirrors the editor's columns, which follow its own width. */}
        <div className="@container">
          <div className="grid grid-cols-1 @3xl:grid-cols-12 gap-6 @3xl:gap-8">
            <div className="@3xl:col-span-4">
              <Skeleton className="h-[400px] w-full rounded-xl" />
            </div>
            <div className="@3xl:col-span-8">
              <Skeleton className="h-[600px] w-full rounded-xl" />
            </div>
          </div>
        </div>
      </div>
    );
  }

  if (error || !preset) {
    return (
      <DetailLoadError
        title={<Trans>Error loading preset</Trans>}
        error={error}
        notFound={<Trans>Preset not found</Trans>}
        back={{
          to: '/pipeline/presets',
          label: <Trans>Back to presets</Trans>,
        }}
      />
    );
  }

  return (
    <>
      <PresetEditor
        initialData={preset}
        title={<Trans>Edit Preset: {preset.name}</Trans>}
        onSubmit={onSubmit}
        isUpdating={updateMutation.isPending}
        onDuplicate={handleOpenDuplicate}
        isDuplicating={duplicateMutation.isPending}
      />
      <Dialog open={duplicateOpen} onOpenChange={setDuplicateOpen}>
        <DialogContent>
          <form
            onSubmit={(event) => {
              event.preventDefault();
              handleConfirmDuplicate();
            }}
          >
            <DialogHeader>
              <DialogTitle>
                <Trans>Duplicate to customise</Trans>
              </DialogTitle>
              <DialogDescription>
                <Trans>
                  Create your own editable copy of "
                  {getJobPresetName(preset, i18n)}" without changing the
                  built-in preset.
                </Trans>
              </DialogDescription>
            </DialogHeader>
            <div className="grid gap-2 py-4">
              <Label htmlFor="duplicate-preset-name">
                <Trans>New Preset Name</Trans>
              </Label>
              <Input
                id="duplicate-preset-name"
                value={duplicateName}
                onChange={(event) => setDuplicateName(event.target.value)}
                placeholder={i18n._(msg`Enter a unique name`)}
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setDuplicateOpen(false)}
              >
                <Trans>Cancel</Trans>
              </Button>
              <Button
                type="submit"
                disabled={!duplicateName.trim() || duplicateMutation.isPending}
              >
                {duplicateMutation.isPending ? (
                  <Trans>Cloning...</Trans>
                ) : (
                  <Trans>Create copy</Trans>
                )}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
      <StepInUseDialog refusal={inUse} onClose={() => setInUse(undefined)} />
    </>
  );
}
