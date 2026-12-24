import { useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { BookmarkPlus, Loader2 } from 'lucide-react';
import { toast } from 'sonner';
import { queryKeys } from '@/api/query-keys';
import { STAGES, type PipelineRecipe } from '@/api/schemas';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';
import { Badge } from '@/components/ui/badge';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { DialogForm } from '@/components/shared/dialog-form';
import { STAGE_LABELS } from '@/components/pipeline/stage-fit';
import type { StageStepsMap } from './recipe-plan';
import { saveStagesAsRecipe } from './use-recipes';

interface SaveAsRecipeDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  stages: StageStepsMap;
  requiresDanmu?: boolean;
  defaultName?: string;
  onSaved?: (recipe: PipelineRecipe) => void;
}

function SaveAsRecipeDialogBody({
  stages,
  requiresDanmu,
  defaultName,
  onClose,
  onSaved,
}: {
  stages: StageStepsMap;
  requiresDanmu?: boolean;
  defaultName: string;
  onClose: () => void;
  onSaved?: (recipe: PipelineRecipe) => void;
}) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const [name, setName] = useState(defaultName);
  const [description, setDescription] = useState('');

  const activeStages = STAGES.filter((stage) => stages[stage].length > 0);

  const mutation = useMutation({
    mutationFn: () =>
      saveStagesAsRecipe({
        name,
        description,
        stages,
        requiresDanmu,
      }),
    onSuccess: (created) => {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.recipes.all,
      });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.workflows.all,
      });
      toast.success(i18n._(msg`Saved recipe “${created.name}”`));
      onClose();
      onSaved?.(created);
    },
    onError: (error) => {
      toast.error(i18n._(msg`Failed to save recipe: ${error.message}`));
    },
  });

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!name.trim() || activeStages.length === 0 || mutation.isPending) return;
    mutation.mutate();
  };

  return (
    <DialogForm onSubmit={handleSubmit}>
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2">
          <BookmarkPlus className="h-4 w-4 text-primary" />
          <Trans>Save as recipe</Trans>
        </DialogTitle>
        <DialogDescription>
          <Trans>
            Save these post-processing stages as a reusable recipe you can apply
            across templates and streamers.
          </Trans>
        </DialogDescription>
      </DialogHeader>

      <div className="space-y-4 py-4">
        <div className="flex flex-wrap items-center gap-1.5">
          {activeStages.map((stage) => (
            <Badge key={stage} variant="secondary" className="text-[11px]">
              {i18n._(STAGE_LABELS[stage])} ({stages[stage].length})
            </Badge>
          ))}
        </div>

        <div className="space-y-1.5">
          <Label htmlFor="recipe-name">
            <Trans>Recipe name</Trans>
          </Label>
          <Input
            id="recipe-name"
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={i18n._(msg`e.g. Burn Chat & Cloud Backup`)}
            autoFocus
          />
        </div>

        <div className="space-y-1.5">
          <Label htmlFor="recipe-description">
            <Trans>Description (optional)</Trans>
          </Label>
          <Textarea
            id="recipe-description"
            value={description}
            onChange={(event) => setDescription(event.target.value)}
            placeholder={i18n._(
              msg`Briefly describe what files this recipe produces`,
            )}
            rows={2}
          />
        </div>
      </div>

      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          <Trans>Cancel</Trans>
        </Button>
        <Button
          type="submit"
          disabled={
            !name.trim() || activeStages.length === 0 || mutation.isPending
          }
        >
          {mutation.isPending && (
            <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
          )}
          <Trans>Save recipe</Trans>
        </Button>
      </DialogFooter>
    </DialogForm>
  );
}

/**
 * Prompts for a recipe name and description, creates any needed stage workflows,
 * and saves the current three-stage setup as a reusable recipe.
 */
export function SaveAsRecipeDialog({
  open,
  onOpenChange,
  stages,
  requiresDanmu,
  defaultName = '',
  onSaved,
}: SaveAsRecipeDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md border-border/50">
        {open && (
          <SaveAsRecipeDialogBody
            stages={stages}
            requiresDanmu={requiresDanmu}
            defaultName={defaultName}
            onClose={() => onOpenChange(false)}
            onSaved={onSaved}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}
