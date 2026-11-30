import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { BookOpen, Loader2 } from 'lucide-react';
import { toast } from 'sonner';
import { queryKeys } from '@/api/query-keys';
import type { PipelineRecipe } from '@/api/schemas';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Textarea } from '@/components/ui/textarea';
import {
  createPipelineRecipe,
  listPipelinePresets,
  updatePipelineRecipe,
} from '@/server/functions/pipeline';
import {
  getPipelinePresetName,
  getRecipeName,
} from '@/components/pipeline/presets/default-presets-i18n';
import { StepUsageBadge } from '@/components/pipeline/step-usage';

const NONE_VALUE = '__none__';

export interface RecipeEditorDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** When set and `mode === 'edit'`, updates this recipe; when `'duplicate'`, pre-fills a new recipe. */
  recipe?: PipelineRecipe | null;
  mode: 'create' | 'edit' | 'duplicate';
}

function RecipeEditorDialogBody({
  recipe,
  mode,
  onClose,
}: {
  recipe?: PipelineRecipe | null;
  mode: 'create' | 'edit' | 'duplicate';
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const [name, setName] = useState(
    mode === 'edit' && recipe
      ? recipe.name
      : mode === 'duplicate' && recipe
        ? i18n._(msg`${getRecipeName(recipe, i18n)} (Copy)`)
        : '',
  );
  const [description, setDescription] = useState(recipe?.description ?? '');
  const [segmentWorkflow, setSegmentWorkflow] = useState(
    recipe?.segment_workflow ?? NONE_VALUE,
  );
  const [pairedWorkflow, setPairedWorkflow] = useState(
    recipe?.paired_workflow ?? NONE_VALUE,
  );
  const [sessionWorkflow, setSessionWorkflow] = useState(
    recipe?.session_workflow ?? NONE_VALUE,
  );
  const [requiresDanmu, setRequiresDanmu] = useState(
    recipe?.requires_danmu ?? false,
  );

  const { data: workflowsData } = useQuery({
    queryKey: queryKeys.pipeline.workflows.list({ limit: 100, offset: 0 }),
    queryFn: () => listPipelinePresets({ data: { limit: 100, offset: 0 } }),
    staleTime: 30_000,
  });
  const workflows = workflowsData?.presets ?? [];

  const toNullable = (value: string) => (value === NONE_VALUE ? null : value);

  const hasAnyStage =
    segmentWorkflow !== NONE_VALUE ||
    pairedWorkflow !== NONE_VALUE ||
    sessionWorkflow !== NONE_VALUE;

  const mutation = useMutation({
    mutationFn: async () => {
      const payload = {
        name: name.trim(),
        description: description.trim() || null,
        segment_workflow: toNullable(segmentWorkflow),
        paired_workflow: toNullable(pairedWorkflow),
        session_workflow: toNullable(sessionWorkflow),
        requires_danmu: requiresDanmu || pairedWorkflow !== NONE_VALUE,
      };
      if (mode === 'edit' && recipe) {
        return updatePipelineRecipe({ data: { id: recipe.id, data: payload } });
      }
      return createPipelineRecipe({ data: payload });
    },
    onSuccess: (saved) => {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.recipes.all,
      });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.workflows.all,
      });
      toast.success(
        mode === 'edit'
          ? i18n._(msg`Updated recipe “${saved.name}”`)
          : i18n._(msg`Created recipe “${saved.name}”`),
      );
      onClose();
    },
    onError: (error) => {
      toast.error(i18n._(msg`Failed to save recipe: ${error.message}`));
    },
  });

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!name.trim() || !hasAnyStage || mutation.isPending) return;
    mutation.mutate();
  };

  const renderWorkflowSelect = (
    id: string,
    label: string,
    value: string,
    onChange: (next: string) => void,
  ) => {
    const hasSelectedOption =
      value === NONE_VALUE || workflows.some((wf) => wf.name === value);
    return (
      <div className="space-y-1.5">
        <Label htmlFor={id} className="text-xs">
          {label}
        </Label>
        <Select value={value} onValueChange={onChange}>
          <SelectTrigger id={id} className="h-9 text-xs">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NONE_VALUE}>
              <Trans>None (leave stage empty)</Trans>
            </SelectItem>
            {!hasSelectedOption && (
              <SelectItem value={value}>{value}</SelectItem>
            )}
            {workflows.map((wf) => (
              <SelectItem key={wf.id} value={wf.name}>
                {getPipelinePresetName(wf, i18n)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    );
  };

  return (
    <form onSubmit={handleSubmit}>
      <DialogHeader>
        <DialogTitle className="flex flex-wrap items-center gap-2">
          <BookOpen className="h-4 w-4 text-primary" />
          {mode === 'edit' ? (
            <Trans>Edit recipe</Trans>
          ) : mode === 'duplicate' ? (
            <Trans>Duplicate recipe</Trans>
          ) : (
            <Trans>Create recipe</Trans>
          )}
          {mode === 'edit' && (
            <StepUsageBadge users={recipe?.used_by} className="ml-auto" />
          )}
        </DialogTitle>
        <DialogDescription className="text-xs">
          <Trans>
            Link up to three stage workflows under one outcome-focused name.
          </Trans>
        </DialogDescription>
      </DialogHeader>

      <div className="space-y-4 py-4">
        <div className="space-y-1.5">
          <Label htmlFor="editor-recipe-name" className="text-xs">
            <Trans>Name</Trans>
          </Label>
          <Input
            id="editor-recipe-name"
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={i18n._(msg`e.g. MP4 + Cloud Archive`)}
            autoFocus
          />
        </div>

        <div className="space-y-1.5">
          <Label htmlFor="editor-recipe-description" className="text-xs">
            <Trans>Description (optional)</Trans>
          </Label>
          <Textarea
            id="editor-recipe-description"
            value={description}
            onChange={(event) => setDescription(event.target.value)}
            rows={2}
            placeholder={i18n._(msg`Explain what files the user ends up with`)}
          />
        </div>

        <div className="space-y-3 rounded-xl border border-border/50 bg-muted/20 p-3">
          {renderWorkflowSelect(
            'recipe-stage-segment',
            i18n._(msg`Stage 1 · Every part`),
            segmentWorkflow,
            setSegmentWorkflow,
          )}
          {renderWorkflowSelect(
            'recipe-stage-paired',
            i18n._(msg`Stage 2 · Part + chat ready`),
            pairedWorkflow,
            setPairedWorkflow,
          )}
          {renderWorkflowSelect(
            'recipe-stage-session',
            i18n._(msg`Stage 3 · Stream ended`),
            sessionWorkflow,
            setSessionWorkflow,
          )}
        </div>

        <div className="flex items-center gap-2">
          <Checkbox
            id="recipe-requires-danmu"
            checked={requiresDanmu || pairedWorkflow !== NONE_VALUE}
            disabled={pairedWorkflow !== NONE_VALUE}
            onCheckedChange={(checked) => setRequiresDanmu(Boolean(checked))}
          />
          <Label
            htmlFor="recipe-requires-danmu"
            className="text-xs font-normal text-muted-foreground cursor-pointer"
          >
            <Trans>Requires Record Danmu enabled</Trans>
          </Label>
        </div>
      </div>

      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          <Trans>Cancel</Trans>
        </Button>
        <Button
          type="submit"
          disabled={!name.trim() || !hasAnyStage || mutation.isPending}
        >
          {mutation.isPending && (
            <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
          )}
          {mode === 'edit' ? (
            <Trans>Save changes</Trans>
          ) : (
            <Trans>Create recipe</Trans>
          )}
        </Button>
      </DialogFooter>
    </form>
  );
}

export function RecipeEditorDialog({
  open,
  onOpenChange,
  recipe,
  mode,
}: RecipeEditorDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg border-border/50">
        {open && (
          <RecipeEditorDialogBody
            recipe={recipe}
            mode={mode}
            onClose={() => onOpenChange(false)}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}
