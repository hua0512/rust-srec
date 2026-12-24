import { useMemo, useState } from 'react';
import { BookOpen, Layers, Search, Wand2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { JobPreset, PipelineRecipe } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Skeleton } from '@/components/ui/skeleton';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  getRecipeDescription,
  getRecipeName,
} from '@/components/pipeline/presets/default-presets-i18n';
import { RecipeCard } from './recipe-card';
import { planRecipeApplication, type StageStepsMap } from './recipe-plan';
import { SetupWizardPanel } from './setup-wizard-panel';
import { usePipelineRecipes, useRecipeJobPresets } from './use-recipes';

export interface ChoosePipelineApplyPayload {
  stages: StageStepsMap;
  enableDanmu: boolean;
  /** Label shown in the undo toast (recipe name, combined count, or wizard). */
  label: string;
}

export interface ChoosePipelineDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialTab?: 'recipes' | 'wizard';
  presets?: readonly JobPreset[];
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  canEnableDanmu?: boolean;
  onApply: (payload: ChoosePipelineApplyPayload) => void;
}

/**
 * Inner content mounted only while the dialog is open so tab, search, and
 * selection always start fresh from the caller's `initialTab`.
 */
function ChoosePipelineDialogBody({
  initialTab,
  presets: externalPresets,
  recordDanmuOn,
  danmuUnsupported,
  canEnableDanmu,
  onApply,
  onClose,
}: Omit<ChoosePipelineDialogProps, 'open' | 'onOpenChange'> & {
  initialTab: 'recipes' | 'wizard';
  danmuUnsupported: boolean;
  canEnableDanmu: boolean;
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const [tab, setTab] = useState<'recipes' | 'wizard'>(initialTab);
  const [search, setSearch] = useState('');
  const [selectedIds, setSelectedIds] = useState<string[]>([]);

  const { data: recipesData, isLoading } = usePipelineRecipes();
  const loadedPresets = useRecipeJobPresets(!externalPresets);
  const presets = externalPresets ?? loadedPresets;
  const recipes = useMemo(
    () => recipesData?.recipes ?? [],
    [recipesData?.recipes],
  );

  const filteredRecipes = useMemo(() => {
    const query = search.trim().toLowerCase();
    if (!query) return recipes;
    return recipes.filter((recipe) => {
      const title = getRecipeName(recipe, i18n).toLowerCase();
      const desc = getRecipeDescription(recipe, i18n).toLowerCase();
      return (
        title.includes(query) ||
        desc.includes(query) ||
        recipe.name.toLowerCase().includes(query)
      );
    });
  }, [i18n, recipes, search]);

  const selectedRecipes = useMemo(
    () =>
      selectedIds
        .map((id) => recipes.find((recipe) => recipe.id === id))
        .filter((recipe): recipe is PipelineRecipe => recipe !== undefined),
    [recipes, selectedIds],
  );

  const toggleSelected = (id: string) => {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  const applyRecipes = (list: readonly PipelineRecipe[]) => {
    if (list.length === 0) return;
    const plan = planRecipeApplication(list, presets);
    const enableDanmu =
      !danmuUnsupported &&
      plan.requiresDanmu &&
      recordDanmuOn === false &&
      canEnableDanmu;
    const label =
      list.length === 1
        ? getRecipeName(list[0], i18n)
        : i18n._(msg`${list.length} combined recipes`);
    onApply({ stages: plan.stages, enableDanmu, label });
    onClose();
  };

  return (
    <>
      <DialogHeader className="px-6 pt-5 pb-3 border-b border-border/40 shrink-0">
        <DialogTitle className="text-base font-semibold">
          <Trans>Choose what happens after recording</Trans>
        </DialogTitle>
        <DialogDescription className="text-xs">
          <Trans>
            Pick one or more ready-made recipes, or answer a few quick questions
            to build a tailored plan.
          </Trans>
        </DialogDescription>
      </DialogHeader>

      <Tabs
        value={tab}
        onValueChange={(value) => setTab(value as 'recipes' | 'wizard')}
        className="flex-1 flex flex-col min-h-0"
      >
        <div className="px-6 pt-3 pb-2 flex flex-wrap items-center justify-between gap-3 border-b border-border/40 shrink-0">
          <TabsList className="h-9">
            <TabsTrigger value="recipes" className="gap-1.5 text-xs">
              <BookOpen className="h-3.5 w-3.5" />
              <Trans>Recipes gallery</Trans>
            </TabsTrigger>
            <TabsTrigger value="wizard" className="gap-1.5 text-xs">
              <Wand2 className="h-3.5 w-3.5" />
              <Trans>Setup wizard</Trans>
            </TabsTrigger>
          </TabsList>

          {tab === 'recipes' && (
            <div className="relative flex-1 max-w-xs min-w-[180px]">
              <Search className="h-3.5 w-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <Input
                value={search}
                onChange={(event) => setSearch(event.target.value)}
                placeholder={i18n._(msg`Search recipes…`)}
                className="h-8 pl-8 text-xs"
              />
            </div>
          )}
        </div>

        <TabsContent
          value="recipes"
          className="flex-1 overflow-y-auto px-6 py-4 mt-0 space-y-4"
        >
          {isLoading ? (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {[1, 2, 3, 4].map((i) => (
                <Skeleton key={i} className="h-44 rounded-2xl" />
              ))}
            </div>
          ) : filteredRecipes.length > 0 ? (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {filteredRecipes.map((recipe) => (
                <RecipeCard
                  key={recipe.id}
                  recipe={recipe}
                  presets={presets}
                  selected={selectedIds.includes(recipe.id)}
                  onToggleSelect={() => toggleSelected(recipe.id)}
                  onUseSingle={() => applyRecipes([recipe])}
                  recordDanmuOn={recordDanmuOn}
                  danmuUnsupported={danmuUnsupported}
                  canEnableDanmu={canEnableDanmu}
                />
              ))}
            </div>
          ) : (
            <div className="py-12 text-center text-sm text-muted-foreground space-y-2">
              <p>
                <Trans>No matching recipes found.</Trans>
              </p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => setTab('wizard')}
              >
                <Wand2 className="mr-1.5 h-3.5 w-3.5" />
                <Trans>Build with setup wizard</Trans>
              </Button>
            </div>
          )}
        </TabsContent>

        <TabsContent
          value="wizard"
          className="flex-1 overflow-y-auto px-6 py-4 mt-0"
        >
          <SetupWizardPanel
            presets={presets}
            recordDanmuOn={recordDanmuOn}
            danmuUnsupported={danmuUnsupported}
            canEnableDanmu={canEnableDanmu}
            onApply={({ stages, enableDanmu, savedRecipe }) => {
              if (savedRecipe) {
                const linked = planRecipeApplication([savedRecipe], presets);
                onApply({
                  stages: linked.stages,
                  enableDanmu,
                  label: savedRecipe.name,
                });
              } else {
                onApply({
                  stages,
                  enableDanmu,
                  label: i18n._(msg`Setup wizard plan`),
                });
              }
              onClose();
            }}
          />
        </TabsContent>
      </Tabs>

      {tab === 'recipes' && selectedRecipes.length > 0 && (
        <div className="px-6 py-3 border-t border-border/50 bg-muted/30 flex flex-wrap items-center justify-between gap-3 shrink-0">
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <Layers className="h-3.5 w-3.5 text-primary" />
            <span className="font-medium text-foreground">
              <Trans>{selectedRecipes.length} selected</Trans>
            </span>
            {selectedRecipes.map((recipe) => (
              <Badge
                key={recipe.id}
                variant="secondary"
                className="text-[11px] font-normal"
              >
                {getRecipeName(recipe, i18n)}
              </Badge>
            ))}
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => setSelectedIds([])}
            >
              <Trans>Clear</Trans>
            </Button>
            <Button
              type="button"
              size="sm"
              onClick={() => applyRecipes(selectedRecipes)}
            >
              {selectedRecipes.length === 1 ? (
                <Trans>Apply recipe</Trans>
              ) : (
                <Trans>Combine & apply</Trans>
              )}
            </Button>
          </div>
        </div>
      )}
    </>
  );
}

/**
 * Unified "Choose what happens" dialog combining the outcome-based Recipes
 * Gallery (single-click apply or combine several) and the guided Setup Wizard.
 */
export function ChoosePipelineDialog({
  open,
  onOpenChange,
  initialTab = 'recipes',
  presets,
  recordDanmuOn,
  danmuUnsupported = false,
  canEnableDanmu = false,
  onApply,
}: ChoosePipelineDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-5xl max-h-[88vh] flex flex-col p-0 overflow-hidden border-border/50">
        {open && (
          <ChoosePipelineDialogBody
            initialTab={initialTab}
            presets={presets}
            recordDanmuOn={recordDanmuOn}
            danmuUnsupported={danmuUnsupported}
            canEnableDanmu={canEnableDanmu}
            onApply={onApply}
            onClose={() => onOpenChange(false)}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}
