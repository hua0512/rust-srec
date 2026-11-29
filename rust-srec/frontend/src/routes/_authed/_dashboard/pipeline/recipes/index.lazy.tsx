import { createLazyFileRoute } from '@tanstack/react-router';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { AnimatePresence, motion } from 'motion/react';
import { useCallback, useState } from 'react';
import { BookOpen, Plus } from 'lucide-react';
import { toast } from 'sonner';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { queryKeys } from '@/api/query-keys';
import type { PipelineRecipe } from '@/api/schemas';
import { deletePipelineRecipe } from '@/server/functions/pipeline';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { DashboardHeader } from '@/components/shared/dashboard-header';
import { SearchInput } from '@/components/shared/search-input';
import { ListPagination } from '@/components/shared/list-pagination';
import { PageEmptyState } from '@/components/shared/list-panel';
import { CreateFab } from '@/components/shared/page-actions';
import { QueryError } from '@/components/shared/query-error';
import { useUpdateSearch } from '@/hooks/use-update-search';
import { containerVariants, itemVariants } from '@/lib/animation';
import { CARD_GRID } from '@/lib/grid';
import { cn } from '@/lib/utils';
import { getRecipeName } from '@/components/pipeline/presets/default-presets-i18n';
import { RecipeCard } from '@/components/pipeline/recipes/recipe-card';
import { RecipeEditorDialog } from '@/components/pipeline/recipes/recipe-editor-dialog';
import {
  usePipelineRecipes,
  useRecipeJobPresets,
} from '@/components/pipeline/recipes/use-recipes';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/pipeline/recipes/',
)({
  component: RecipesPage,
});

function RecipesPage() {
  const search = Route.useSearch();
  const updateSearch = useUpdateSearch<typeof search>();
  const queryClient = useQueryClient();
  const { i18n } = useLingui();

  const debouncedSearch = search.q ?? '';
  const pageSize = search.size ?? 24;
  const currentPage = (search.page ?? 1) - 1;

  const [editorState, setEditorState] = useState<{
    open: boolean;
    mode: 'create' | 'edit' | 'duplicate';
    recipe: PipelineRecipe | null;
  }>({ open: false, mode: 'create', recipe: null });
  const [pendingDelete, setPendingDelete] = useState<PipelineRecipe | null>(
    null,
  );

  const { data, isLoading, isError, error, refetch } = usePipelineRecipes({
    search: debouncedSearch || undefined,
    limit: pageSize,
    offset: currentPage * pageSize,
  });
  const presets = useRecipeJobPresets(true);

  const recipes = data?.recipes ?? [];
  const totalCount = data?.total ?? 0;

  const handlePageIndexChange = useCallback(
    (index: number) =>
      updateSearch({ page: index > 0 ? index + 1 : undefined }),
    [updateSearch],
  );

  const deleteMutation = useMutation({
    mutationFn: deletePipelineRecipe,
    onSuccess: () => {
      toast.success(i18n._(msg`Recipe deleted successfully`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.recipes.all,
      });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.workflows.all,
      });
    },
    onError: (err) => {
      toast.error(i18n._(msg`Failed to delete recipe: ${err.message}`));
    },
  });

  const openCreate = () =>
    setEditorState({ open: true, mode: 'create', recipe: null });

  return (
    <div className="min-h-screen space-y-6">
      <DashboardHeader
        icon={BookOpen}
        title={<Trans>Recipes</Trans>}
        subtitle={
          <Trans>
            Ready-made post-processing bundles linking stages together by
            outcome
          </Trans>
        }
        actions={
          <>
            <SearchInput
              defaultValue={debouncedSearch}
              onSearch={(value) =>
                updateSearch({ q: value || undefined, page: undefined })
              }
              placeholder={i18n._(msg`Search recipes...`)}
              className="flex-1 md:w-64 min-w-[200px]"
            />
            <Badge
              variant="secondary"
              className="h-9 px-3 text-sm whitespace-nowrap"
            >
              {totalCount} <Trans>recipes</Trans>
            </Badge>
          </>
        }
      />

      <div className="p-4 md:px-8 pb-20 w-full space-y-6">
        <AnimatePresence mode="wait">
          {isError && !data ? (
            <QueryError
              key="error"
              title={<Trans>Failed to load recipes</Trans>}
              error={error}
              onRetry={() => void refetch()}
            />
          ) : isLoading ? (
            <div className={cn(CARD_GRID, 'gap-5')}>
              {[1, 2, 3, 4, 5, 6].map((i) => (
                <Skeleton key={i} className="h-52 rounded-2xl" />
              ))}
            </div>
          ) : recipes.length > 0 ? (
            <motion.div
              key="list"
              className={cn(CARD_GRID, 'gap-5')}
              variants={containerVariants}
              initial="hidden"
              animate="visible"
              exit="exit"
            >
              {recipes.map((recipe) => (
                <motion.div key={recipe.id} variants={itemVariants}>
                  <RecipeCard
                    recipe={recipe}
                    presets={presets}
                    onEdit={() =>
                      setEditorState({ open: true, mode: 'edit', recipe })
                    }
                    onDuplicate={() =>
                      setEditorState({ open: true, mode: 'duplicate', recipe })
                    }
                    onDelete={() => setPendingDelete(recipe)}
                  />
                </motion.div>
              ))}
            </motion.div>
          ) : (
            <PageEmptyState
              key="empty"
              icon={BookOpen}
              title={
                debouncedSearch ? (
                  <Trans>No recipes found</Trans>
                ) : (
                  <Trans>No recipes yet</Trans>
                )
              }
              help={
                debouncedSearch ? (
                  <Trans>Try adjusting your search.</Trans>
                ) : (
                  <Trans>
                    Bundle stage workflows into reusable recipes you can apply
                    to any template or streamer in one click.
                  </Trans>
                )
              }
              action={
                !debouncedSearch && (
                  <Button onClick={openCreate} size="lg">
                    <Plus className="mr-2 h-5 w-5" />
                    <Trans>Create Recipe</Trans>
                  </Button>
                )
              }
            />
          )}
        </AnimatePresence>

        <ListPagination
          pageIndex={currentPage}
          totalCount={data?.total}
          pageSize={pageSize}
          onPageIndexChange={handlePageIndexChange}
          onPageSizeChange={(size) => updateSearch({ size, page: undefined })}
        />

        <CreateFab label={i18n._(msg`Create Recipe`)} onClick={openCreate} />

        <RecipeEditorDialog
          open={editorState.open}
          mode={editorState.mode}
          recipe={editorState.recipe}
          onOpenChange={(open) => setEditorState((prev) => ({ ...prev, open }))}
        />

        <AlertDialog
          open={pendingDelete !== null}
          onOpenChange={(open) => {
            if (!open) setPendingDelete(null);
          }}
        >
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                <Trans>Delete Recipe?</Trans>
              </AlertDialogTitle>
              <AlertDialogDescription>
                {pendingDelete && (
                  <Trans>
                    This removes the recipe “
                    {getRecipeName(pendingDelete, i18n)}”. Its stage workflows
                    and any existing streamer or template settings stay intact.
                  </Trans>
                )}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>
                <Trans>Cancel</Trans>
              </AlertDialogCancel>
              <AlertDialogAction
                className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
                onClick={() => {
                  if (pendingDelete) {
                    deleteMutation.mutate({ data: pendingDelete.id });
                    setPendingDelete(null);
                  }
                }}
              >
                <Trans>Delete</Trans>
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
    </div>
  );
}
