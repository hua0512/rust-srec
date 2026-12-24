import { useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import { invalidateProxyQueries } from '@/api/proxies';
import { invalidatePipelineChecks } from '@/components/pipeline/review/use-lint-report';
import { defaultCategoryForProcessor } from '@/components/pipeline/preset-summary';
import { createJobPreset } from '@/server/functions/job';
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
import { DialogForm } from '@/components/shared/dialog-form';

export interface SaveAsPresetDraft {
  processor: string;
  config: Record<string, unknown>;
  defaultName: string;
  defaultDescription: string;
}

interface SaveAsPresetDialogProps {
  draft: SaveAsPresetDraft | null;
  onClose: () => void;
  onSaved: (presetName: string, linkToStep: boolean) => void;
}

function SaveAsPresetDialogForm({
  draft,
  onClose,
  onSaved,
}: {
  draft: SaveAsPresetDraft;
  onClose: () => void;
  onSaved: (presetName: string, linkToStep: boolean) => void;
}) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const [name, setName] = useState(draft.defaultName);
  const [description, setDescription] = useState(draft.defaultDescription);
  const [linkToStep, setLinkToStep] = useState(true);

  const createMutation = useMutation({
    mutationFn: createJobPreset,
    onSuccess: (created) => {
      toast.success(i18n._(msg`Saved action preset “${created.name}”`));
      void invalidateProxyQueries(queryClient);
      void invalidatePipelineChecks(queryClient);
      onSaved(created.name, linkToStep);
    },
    onError: (error) => {
      toast.error(i18n._(msg`Failed to save preset: ${error.message}`));
    },
  });

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    const trimmedName = name.trim();
    if (!trimmedName || createMutation.isPending) return;
    const presetId =
      typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
        ? crypto.randomUUID()
        : `preset-${Date.now()}`;
    createMutation.mutate({
      data: {
        id: presetId,
        name: trimmedName,
        description: description.trim() || undefined,
        category: defaultCategoryForProcessor(draft.processor),
        processor: draft.processor,
        config: draft.config,
      },
    });
  };

  return (
    <DialogForm onSubmit={handleSubmit}>
      <DialogHeader>
        <DialogTitle>
          <Trans>Save as action preset</Trans>
        </DialogTitle>
        <DialogDescription>
          <Trans>
            Save these settings to your preset library so you can reuse them in
            other stages and workflows.
          </Trans>
        </DialogDescription>
      </DialogHeader>
      <div className="space-y-4 py-4">
        <div className="space-y-2">
          <Label htmlFor="save-as-preset-name">
            <Trans>Preset Name</Trans>
          </Label>
          <Input
            id="save-as-preset-name"
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={i18n._(msg`Enter a unique name`)}
          />
        </div>
        <div className="space-y-2">
          <Label htmlFor="save-as-preset-description">
            <Trans>Description</Trans>
          </Label>
          <Input
            id="save-as-preset-description"
            value={description}
            onChange={(event) => setDescription(event.target.value)}
            placeholder={i18n._(msg`Optional description for this preset`)}
          />
        </div>
        <div className="flex items-start gap-2.5 rounded-lg border border-border/50 bg-muted/20 p-3">
          <Checkbox
            id="link-saved-preset"
            checked={linkToStep}
            onCheckedChange={(checked) => setLinkToStep(Boolean(checked))}
            className="mt-0.5"
          />
          <label
            htmlFor="link-saved-preset"
            className="space-y-0.5 text-xs leading-relaxed cursor-pointer"
          >
            <span className="block font-medium text-foreground">
              <Trans>Link this step to the new preset</Trans>
            </span>
            <span className="block text-muted-foreground">
              <Trans>
                Future edits to the preset will update this step automatically.
              </Trans>
            </span>
          </label>
        </div>
      </div>
      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          <Trans>Cancel</Trans>
        </Button>
        <Button
          type="submit"
          disabled={!name.trim() || createMutation.isPending}
        >
          {createMutation.isPending ? (
            <Trans>Saving...</Trans>
          ) : (
            <Trans>Save preset</Trans>
          )}
        </Button>
      </DialogFooter>
    </DialogForm>
  );
}

/**
 * Dialog that saves an inline step's validated configuration to the job preset
 * library and optionally rewrites the step to reference the new preset.
 */
export function SaveAsPresetDialog({
  draft,
  onClose,
  onSaved,
}: SaveAsPresetDialogProps) {
  return (
    <Dialog
      open={draft !== null}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <DialogContent>
        {draft && (
          <SaveAsPresetDialogForm
            draft={draft}
            onClose={onClose}
            onSaved={onSaved}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}
