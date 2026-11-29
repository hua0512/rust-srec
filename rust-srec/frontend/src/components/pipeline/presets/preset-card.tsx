import { JobPresetSchema } from '@/api/schemas';
import { CardContent } from '@/components/ui/card';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Edit, Trash, CopyPlus, Sparkles } from 'lucide-react';
import { z } from 'zod';
import { Badge } from '@/components/ui/badge';
import {
  CardHeaderRow,
  CardIconTile,
  CardMenuButton,
  CardMetaFooter,
  DecoratedCard,
} from '@/components/shared/decorated-card';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  getStepBadgeColor,
  getStepIcon,
  PROCESSOR_META,
  resolveProcessorType,
} from '@/components/pipeline/constants';
import {
  getJobPresetDescription,
  getJobPresetName,
  isDefaultPreset,
} from './default-presets-i18n';
import { StageChips } from '../stage-chips';
import { findContract, useProcessorContracts } from '../stage-fit';
import { getPresetIoFlow, summarizePresetConfig } from '../preset-summary';
import { IoFlowChip, StepUsageBadge } from '../step-usage';

interface PresetCardProps {
  preset: z.infer<typeof JobPresetSchema>;
  onEdit: (preset: z.infer<typeof JobPresetSchema>) => void;
  onDelete: (id: string) => void;
  onClone?: (preset: z.infer<typeof JobPresetSchema>) => void;
}

export function PresetCard({
  preset,
  onEdit,
  onDelete,
  onClone,
}: PresetCardProps) {
  const { i18n } = useLingui();
  const contract = findContract(useProcessorContracts(), preset.processor);
  const Icon = getStepIcon(preset.processor);
  const colorClass = getStepBadgeColor(
    preset.processor,
    preset.category ?? undefined,
  );
  const processorType = resolveProcessorType(preset.processor);
  const actionLabel = processorType
    ? i18n._(PROCESSOR_META[processorType].label)
    : preset.processor;
  const builtIn = isDefaultPreset(preset.id);

  const config: Record<string, unknown> = preset.config ?? {};
  const ioFlow = getPresetIoFlow(i18n, preset.processor, config);
  const configSummary = summarizePresetConfig(i18n, preset.processor, config);

  const description = getJobPresetDescription(preset, i18n);

  return (
    <DecoratedCard>
      <CardHeaderRow
        icon={<CardIconTile icon={Icon} className={colorClass} />}
        title={getJobPresetName(preset, i18n)}
        subtitle={
          <span className="inline-flex flex-wrap items-center gap-1.5">
            <span>{actionLabel}</span>
            {builtIn && (
              <Badge
                variant="secondary"
                className="h-4 px-1.5 text-[9px] font-medium gap-0.5"
              >
                <Sparkles className="h-2.5 w-2.5" />
                <Trans>Built-in</Trans>
              </Badge>
            )}
          </span>
        }
        actions={
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <CardMenuButton />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-52">
              <DropdownMenuItem onClick={() => onEdit(preset)}>
                <Edit className="mr-2 h-4 w-4" /> <Trans>Edit</Trans>
              </DropdownMenuItem>
              {onClone && (
                <DropdownMenuItem onClick={() => onClone(preset)}>
                  <CopyPlus className="mr-2 h-4 w-4" />
                  {builtIn ? (
                    <Trans>Duplicate to customise</Trans>
                  ) : (
                    <Trans>Clone</Trans>
                  )}
                </DropdownMenuItem>
              )}
              <AlertDialog>
                <AlertDialogTrigger asChild>
                  <DropdownMenuItem
                    className="text-destructive focus:text-destructive"
                    onSelect={(e) => e.preventDefault()}
                  >
                    <Trash className="mr-2 h-4 w-4" /> <Trans>Delete</Trans>
                  </DropdownMenuItem>
                </AlertDialogTrigger>
                <AlertDialogContent>
                  <AlertDialogHeader>
                    <AlertDialogTitle>
                      <Trans>Delete Preset?</Trans>
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                      <Trans>
                        This will permanently delete the preset "{preset.name}".
                        Pipelines using this preset may fail if not updated.
                      </Trans>
                    </AlertDialogDescription>
                  </AlertDialogHeader>
                  <AlertDialogFooter>
                    <AlertDialogCancel>
                      <Trans>Cancel</Trans>
                    </AlertDialogCancel>
                    <AlertDialogAction
                      onClick={() => onDelete(preset.id)}
                      className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
                    >
                      <Trans>Delete</Trans>
                    </AlertDialogAction>
                  </AlertDialogFooter>
                </AlertDialogContent>
              </AlertDialog>
            </DropdownMenuContent>
          </DropdownMenu>
        }
      />
      <CardContent className="relative pb-4 flex-1 z-10 space-y-3">
        <div className="text-xs text-muted-foreground/80 line-clamp-2 leading-relaxed min-h-[2.5em]">
          {description || (
            <span className="italic opacity-40 text-xs">
              <Trans>No description.</Trans>
            </span>
          )}
        </div>
        {configSummary && (
          <p
            className="rounded-lg border border-border/40 bg-muted/25 px-2.5 py-1.5 text-xs text-foreground/80 leading-snug truncate"
            title={configSummary}
          >
            {configSummary}
          </p>
        )}
        <div className="flex flex-wrap items-center gap-1.5">
          <IoFlowChip flow={ioFlow} />
          <StepUsageBadge users={preset.used_by} />
        </div>
      </CardContent>
      <CardMetaFooter className="gap-2">
        <StageChips
          stages={contract?.checked ? contract.stages : undefined}
          skipsAtSegment={contract?.skips_at_segment}
        />
        <span className="font-mono opacity-50 ml-auto shrink-0">
          #{preset.processor}
        </span>
      </CardMetaFooter>
    </DecoratedCard>
  );
}
