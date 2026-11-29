import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import { invalidateProxyQueries } from '@/api/proxies';
import { invalidatePipelineChecks } from '@/components/pipeline/review/use-lint-report';
import {
  getPipelinePreset,
  updatePipelinePreset,
} from '@/server/functions/pipeline';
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
import { WorkflowEditor } from '@/components/pipeline/workflows/workflow-editor';
import { validateBeforeSave } from '@/components/pipeline/workflows/validation-feedback';
import { Skeleton } from '@/components/ui/skeleton';
import { DetailLoadError } from '@/components/shared/detail-page';
import type { DagStepDefinition } from '@/api/schemas';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/pipeline/workflows/$workflowId',
)({
  component: EditWorkflowPage,
});

function EditWorkflowPage() {
  const { workflowId } = Route.useParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { i18n } = useLingui();
  const [inUse, setInUse] = useState<StepInUse>();

  const {
    data: workflow,
    isLoading,
    error,
  } = useQuery({
    queryKey: queryKeys.pipeline.workflows.detail(workflowId),
    queryFn: () => getPipelinePreset({ data: workflowId }),
  });

  const updateMutation = useMutation({
    mutationFn: updatePipelinePreset,
    onSuccess: () => {
      toast.success(i18n._(msg`Workflow updated successfully`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.workflows.all,
      });
      // Saved proxies count the upload steps that choose them.
      void invalidateProxyQueries(queryClient);
      void invalidatePipelineChecks(queryClient);
      void navigate({ to: '/pipeline/workflows' });
    },
    onError: (error) => {
      // Saving refuses only a rename while pipelines name the workflow.
      const users = stepUsersFromConflict(error);
      if (users && workflow) {
        setInUse({
          change: 'rename',
          step: 'workflow',
          name: workflow.name,
          users,
        });
        return;
      }
      console.error('Failed to update workflow:', error);
      toast.error(i18n._(msg`Failed to update workflow: ${error.message}`));
    },
  });

  const onSubmit = (data: {
    name: string;
    description?: string;
    steps: DagStepDefinition[];
  }) => {
    const dag = { name: data.name, steps: data.steps };
    void validateBeforeSave(i18n, dag).then((proceed) => {
      if (!proceed) return;
      updateMutation.mutate({
        data: {
          id: workflowId,
          data: { name: data.name, description: data.description, dag },
        },
      });
    });
  };

  if (isLoading) {
    return (
      <div className="space-y-6 max-w-5xl mx-auto p-6 md:p-10">
        <div className="flex flex-col gap-4">
          <Skeleton className="h-10 w-1/3" />
          <Skeleton className="h-6 w-1/2" />
        </div>
        <Skeleton className="h-[200px] w-full rounded-xl" />
        <Skeleton className="h-[300px] w-full rounded-xl" />
      </div>
    );
  }

  if (error || !workflow) {
    return (
      <DetailLoadError
        title={<Trans>Error loading workflow</Trans>}
        error={error}
        notFound={<Trans>Workflow not found</Trans>}
        back={{
          to: '/pipeline/workflows',
          label: <Trans>Back to workflows</Trans>,
        }}
      />
    );
  }

  return (
    <>
      <WorkflowEditor
        initialData={workflow}
        title={<Trans>Edit Workflow: {workflow.name}</Trans>}
        onSubmit={onSubmit}
        isUpdating={updateMutation.isPending}
      />
      <StepInUseDialog refusal={inUse} onClose={() => setInUse(undefined)} />
    </>
  );
}
