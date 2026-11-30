import { useMemo } from 'react';
import {
  BookmarkPlus,
  BookOpen,
  FlaskConical,
  Link2,
  Sparkles,
  Unlink,
  Wand2,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { PipelineRecipe } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { COMPACT_CARD_GRID } from '@/lib/grid';
import { cn } from '@/lib/utils';
import { getRecipeName } from '@/components/pipeline/presets/default-presets-i18n';
import { RecipeCard } from '@/components/pipeline/recipes/recipe-card';

const FEATURED_RECIPE_IDS = [
  'recipe-just-mp4',
  'recipe-burn-chat',
  'recipe-cloud-backup',
];

export interface PipelineRecipeBarProps {
  recipes: readonly PipelineRecipe[];
  linkedRecipe: PipelineRecipe | null;
  hasOwnSteps: boolean;
  isAllEmpty: boolean;
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  canEnableDanmu?: boolean;
  onOpenGallery: () => void;
  onOpenWizard: () => void;
  onUseQuickRecipe: (recipe: PipelineRecipe) => void;
  onDetachRecipe: () => void;
  onSaveAsRecipe: () => void;
  /** Shown on a saved streamer's page to dry-run against a past stream. */
  onOpenPreview?: () => void;
}

/**
 * Compact toolbar above the lifecycle canvas showing the currently linked
 * recipe (with Detach), a Save as recipe shortcut for custom setups, quick
 * access to the Recipes gallery and Setup wizard, and an outcome-first
 * quick-start strip when no post-processing is configured yet.
 */
export function PipelineRecipeBar({
  recipes,
  linkedRecipe,
  hasOwnSteps,
  isAllEmpty,
  recordDanmuOn,
  danmuUnsupported,
  canEnableDanmu,
  onOpenGallery,
  onOpenWizard,
  onUseQuickRecipe,
  onDetachRecipe,
  onSaveAsRecipe,
  onOpenPreview,
}: PipelineRecipeBarProps) {
  const { i18n } = useLingui();

  const quickRecipes = useMemo(() => {
    const featured = FEATURED_RECIPE_IDS.map((id) =>
      recipes.find((recipe) => recipe.id === id),
    ).filter((recipe): recipe is PipelineRecipe => recipe !== undefined);
    if (featured.length >= 3) return featured.slice(0, 3);
    const seen = new Set(featured.map((recipe) => recipe.id));
    for (const recipe of recipes) {
      if (!seen.has(recipe.id)) {
        featured.push(recipe);
        seen.add(recipe.id);
      }
      if (featured.length >= 3) break;
    }
    return featured;
  }, [recipes]);

  return (
    <div className="space-y-3">
      {/* Toolbar strip */}
      <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-border/50 bg-muted/20 px-3.5 py-2.5">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          {linkedRecipe ? (
            <>
              <Badge
                variant="secondary"
                className="gap-1.5 px-2.5 py-0.5 text-xs font-medium"
              >
                <Link2 className="h-3 w-3 text-primary" />
                <Trans>Recipe: {getRecipeName(linkedRecipe, i18n)}</Trans>
              </Badge>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={onDetachRecipe}
                className="h-7 px-2 text-xs gap-1 text-muted-foreground hover:text-foreground"
              >
                <Unlink className="h-3 w-3" />
                <Trans>Detach</Trans>
              </Button>
            </>
          ) : hasOwnSteps ? (
            <>
              <span className="text-xs text-muted-foreground">
                <Trans>Custom (no recipe)</Trans>
              </span>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={onSaveAsRecipe}
                className="h-7 px-2.5 text-xs gap-1.5"
              >
                <BookmarkPlus className="h-3.5 w-3.5" />
                <Trans>Save as recipe</Trans>
              </Button>
            </>
          ) : (
            <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
              <Sparkles className="h-3.5 w-3.5 text-primary/70" />
              <Trans>Start from a recipe or build step by step below.</Trans>
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {onOpenPreview && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={onOpenPreview}
              className="h-7 px-2.5 text-xs gap-1.5"
            >
              <FlaskConical className="h-3.5 w-3.5" />
              <Trans>Preview with last stream</Trans>
            </Button>
          )}
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={onOpenGallery}
            className="h-7 px-2.5 text-xs gap-1.5"
          >
            <BookOpen className="h-3.5 w-3.5" />
            <Trans>Recipes</Trans>
          </Button>
          <Button
            type="button"
            variant={isAllEmpty ? 'default' : 'outline'}
            size="sm"
            onClick={onOpenWizard}
            className="h-7 px-2.5 text-xs gap-1.5"
          >
            <Wand2 className="h-3.5 w-3.5" />
            <Trans>Setup wizard</Trans>
          </Button>
        </div>
      </div>

      {/* Empty-state outcome quick-start cards */}
      {isAllEmpty && quickRecipes.length > 0 && (
        <div className="rounded-2xl border border-dashed border-primary/25 bg-primary/[0.02] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="space-y-0.5">
              <h4 className="text-xs font-semibold text-foreground">
                <Trans>Quick-start recipes</Trans>
              </h4>
              <p className="text-[11px] text-muted-foreground">
                <Trans>
                  Pick an outcome to fill the right stages automatically, or
                  open the wizard for custom choices.
                </Trans>
              </p>
            </div>
            <Button
              type="button"
              variant="link"
              size="sm"
              onClick={onOpenGallery}
              className="h-auto p-0 text-xs"
            >
              <Trans>See all recipes</Trans>
            </Button>
          </div>
          <div className={cn(COMPACT_CARD_GRID, 'gap-3')}>
            {quickRecipes.map((recipe) => (
              <RecipeCard
                key={recipe.id}
                recipe={recipe}
                compact
                recordDanmuOn={recordDanmuOn}
                danmuUnsupported={danmuUnsupported}
                canEnableDanmu={canEnableDanmu}
                onUseSingle={() => onUseQuickRecipe(recipe)}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
