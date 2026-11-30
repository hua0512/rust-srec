import { useMemo } from 'react';
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Clock,
  Combine,
  CopyPlus,
  Layers,
  Pencil,
  Sparkles,
  Trash2,
  XCircle,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { JobPreset, PipelineRecipe, Stage } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { computePipelineOutcome } from '@/components/pipeline/pipeline-outcome';
import { PipelineOutcomeBar } from '@/components/pipeline/pipeline-outcome-bar';
import {
  getRecipeDescription,
  getRecipeName,
  isDefaultRecipe,
} from '@/components/pipeline/presets/default-presets-i18n';
import { STAGE_LABELS } from '@/components/pipeline/stage-fit';
import { StepUsageBadge } from '@/components/pipeline/step-usage';
import { toolName } from '@/components/pipeline/workflows/issue-text';

const STAGE_BADGE: Record<Stage, { icon: typeof Layers; cls: string }> = {
  segment: {
    icon: Layers,
    cls: 'border-blue-500/25 bg-blue-500/10 text-blue-700 dark:text-blue-300',
  },
  paired: {
    icon: Combine,
    cls: 'border-orange-500/25 bg-orange-500/10 text-orange-700 dark:text-orange-300',
  },
  session: {
    icon: Clock,
    cls: 'border-violet-500/25 bg-violet-500/10 text-violet-700 dark:text-violet-300',
  },
};

export interface RecipeCardProps {
  recipe: PipelineRecipe;
  presets?: readonly JobPreset[];
  /** Gallery selection state (omit on management page). */
  selected?: boolean;
  onToggleSelect?: () => void;
  onUseSingle?: () => void;
  /** Context readiness signals from the current scope editor (optional). */
  recordDanmuOn?: boolean;
  danmuUnsupported?: boolean;
  canEnableDanmu?: boolean;
  /** Management actions (shown on `/pipeline/recipes`). */
  onEdit?: () => void;
  onDuplicate?: () => void;
  onDelete?: () => void;
  /** Compact layout for the empty-state quick-start strip. */
  compact?: boolean;
}

/**
 * Outcome-focused recipe card showing which lifecycle stages it fills, live
 * tool and danmu readiness checks, expected local/cloud outputs, and either
 * gallery selection actions or management actions.
 */
export function RecipeCard({
  recipe,
  presets = [],
  selected = false,
  onToggleSelect,
  onUseSingle,
  recordDanmuOn,
  danmuUnsupported,
  canEnableDanmu = false,
  onEdit,
  onDuplicate,
  onDelete,
  compact = false,
}: RecipeCardProps) {
  const { i18n } = useLingui();
  const builtIn = isDefaultRecipe(recipe.id);
  const title = getRecipeName(recipe, i18n);
  const description = getRecipeDescription(recipe, i18n);
  const danmuBlocked = Boolean(recipe.requires_danmu && danmuUnsupported);

  const outcome = useMemo(
    () =>
      compact
        ? null
        : computePipelineOutcome({
            stages: {
              segment: recipe.segment_dag?.steps ?? [],
              paired: recipe.paired_dag?.steps ?? [],
              session: recipe.session_dag?.steps ?? [],
            },
            // Show the recipe's intended outcome even if Record Danmu is currently off,
            // unless the platform itself cannot record danmu.
            recordDanmuOn: recipe.requires_danmu
              ? !danmuUnsupported
              : recordDanmuOn,
            danmuUnsupported,
            presets,
          }),
    [
      compact,
      danmuUnsupported,
      presets,
      recipe.paired_dag?.steps,
      recipe.requires_danmu,
      recipe.segment_dag?.steps,
      recipe.session_dag?.steps,
      recordDanmuOn,
    ],
  );

  const missingSet = useMemo(
    () => new Set(recipe.missing_tools),
    [recipe.missing_tools],
  );

  return (
    <div
      className={cn(
        'group relative flex flex-col rounded-2xl border bg-card/80 transition-all',
        selected
          ? 'border-primary ring-2 ring-primary/20 bg-primary/[0.03]'
          : 'border-border/60 hover:border-primary/40 hover:shadow-sm',
        compact ? 'p-3.5 gap-2.5' : 'p-4 gap-3.5',
      )}
    >
      {/* Header */}
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <h4 className="text-sm font-semibold text-foreground leading-snug">
              {title}
            </h4>
            {builtIn && (
              <Badge
                variant="secondary"
                className="h-4 px-1.5 text-[10px] font-normal gap-1"
              >
                <Sparkles className="h-2.5 w-2.5" />
                <Trans>Built-in</Trans>
              </Badge>
            )}
          </div>
          {description && (
            <p
              className={cn(
                'text-xs text-muted-foreground leading-relaxed',
                compact && 'line-clamp-2',
              )}
            >
              {description}
            </p>
          )}
        </div>

        {onToggleSelect && (
          <button
            type="button"
            role="checkbox"
            aria-checked={selected}
            aria-label={i18n._(msg`Select ${title}`)}
            disabled={danmuBlocked}
            onClick={onToggleSelect}
            className={cn(
              'h-5 w-5 rounded-md border flex items-center justify-center shrink-0 mt-0.5 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
              danmuBlocked
                ? 'border-border/50 bg-muted/40 opacity-50 cursor-not-allowed'
                : selected
                  ? 'border-primary bg-primary text-primary-foreground'
                  : 'border-border bg-background hover:border-primary/60',
            )}
          >
            {selected && <Check className="h-3.5 w-3.5" />}
          </button>
        )}
      </div>

      {/* Stage pills + Requirement checks */}
      <div className="flex flex-wrap items-center gap-1.5">
        {recipe.stages.map((stage) => {
          const { icon: Icon, cls } = STAGE_BADGE[stage];
          return (
            <Badge
              key={stage}
              variant="outline"
              className={cn('h-5 px-2 text-[10px] font-medium gap-1', cls)}
            >
              <Icon className="h-2.5 w-2.5 shrink-0" />
              {i18n._(STAGE_LABELS[stage])}
            </Badge>
          );
        })}

        {recipe.required_tools.map((tool) => {
          const missing = missingSet.has(tool);
          return (
            <Badge
              key={tool}
              variant="outline"
              className={cn(
                'h-5 px-2 text-[10px] font-normal gap-1',
                missing
                  ? 'border-destructive/30 bg-destructive/5 text-destructive'
                  : 'border-emerald-500/25 bg-emerald-500/5 text-emerald-700 dark:text-emerald-300',
              )}
            >
              {missing ? (
                <XCircle className="h-2.5 w-2.5 shrink-0" />
              ) : (
                <CheckCircle2 className="h-2.5 w-2.5 shrink-0" />
              )}
              {toolName(tool)}
            </Badge>
          );
        })}

        {recipe.requires_danmu && (
          <Badge
            variant="outline"
            className={cn(
              'h-5 px-2 text-[10px] font-normal gap-1',
              danmuUnsupported
                ? 'border-destructive/30 bg-destructive/5 text-destructive'
                : recordDanmuOn === false
                  ? 'border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-300'
                  : 'border-emerald-500/25 bg-emerald-500/5 text-emerald-700 dark:text-emerald-300',
            )}
          >
            {danmuUnsupported ? (
              <XCircle className="h-2.5 w-2.5 shrink-0" />
            ) : recordDanmuOn === false ? (
              <AlertTriangle className="h-2.5 w-2.5 shrink-0" />
            ) : (
              <CheckCircle2 className="h-2.5 w-2.5 shrink-0" />
            )}
            {danmuUnsupported ? (
              <Trans>No chat on this platform</Trans>
            ) : recordDanmuOn === false && canEnableDanmu ? (
              <Trans>Turns on Record Danmu</Trans>
            ) : (
              <Trans>Record Danmu</Trans>
            )}
          </Badge>
        )}
      </div>

      {/* Live Outcome Preview */}
      {outcome && !outcome.isEmpty && (
        <div className="mt-auto">
          <PipelineOutcomeBar outcome={outcome} />
        </div>
      )}

      {/* Footer: usage / actions */}
      {(onUseSingle ||
        onEdit ||
        onDuplicate ||
        onDelete ||
        (recipe.used_by && recipe.used_by.length > 0)) && (
        <div
          className={cn(
            'flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-border/40',
            compact && 'mt-auto',
          )}
        >
          <div className="min-w-0">
            <StepUsageBadge users={recipe.used_by} />
          </div>

          <div className="flex items-center gap-1.5 ml-auto">
            {onUseSingle && (
              <Button
                type="button"
                size="sm"
                variant={selected ? 'default' : 'outline'}
                disabled={danmuBlocked}
                onClick={onUseSingle}
                className="h-7 px-2.5 text-xs"
              >
                <Trans>Use this</Trans>
              </Button>
            )}

            {onDuplicate && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={onDuplicate}
                className="h-7 px-2 text-xs gap-1"
              >
                <CopyPlus className="h-3 w-3" />
                {builtIn ? (
                  <Trans>Duplicate to customise</Trans>
                ) : (
                  <Trans>Duplicate</Trans>
                )}
              </Button>
            )}

            {onEdit && !builtIn && (
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={onEdit}
                className="h-7 px-2 text-xs gap-1"
              >
                <Pencil className="h-3 w-3" />
                <Trans>Edit</Trans>
              </Button>
            )}

            {onDelete && !builtIn && (
              <Button
                type="button"
                size="icon"
                variant="ghost"
                onClick={onDelete}
                aria-label={i18n._(msg`Delete ${title}`)}
                className="h-7 w-7 text-muted-foreground hover:text-destructive"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
