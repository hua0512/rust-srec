import { createLazyFileRoute, useNavigate } from '@tanstack/react-router';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { motion, AnimatePresence } from 'motion/react';
import { queryKeys } from '@/api/query-keys';
import { invalidateLintReport } from '@/components/pipeline/review/use-lint-report';
import { cloneTemplate } from '@/server/functions';
import { templatesQueryOptions } from '@/api/templates';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { CardSkeleton } from '@/components/shared/card-skeleton';
import { SettingsCard } from '@/components/config/settings-card';
import { TemplateCard } from '@/components/config/templates/template-card';
import { Badge } from '@/components/ui/badge';
import { Input } from '@/components/ui/input';
import { Button } from '@/components/ui/button';
import { Plus, LayoutTemplate } from 'lucide-react';
import { SearchInput } from '@/components/shared/search-input';
import { PageEmptyState } from '@/components/shared/list-panel';
import { QueryError } from '@/components/shared/query-error';
import { useUpdateSearch } from '@/hooks/use-update-search';
import { useState, useMemo } from 'react';
import { Link } from '@tanstack/react-router';
import { toast } from 'sonner';
import { containerVariants, itemVariants } from '@/lib/animation';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Label } from '@/components/ui/label';
import { TemplateSchema } from '@/api/schemas';
import { z } from 'zod';
import { COMPACT_CARD_GRID } from '@/lib/grid';
import { cn } from '@/lib/utils';

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/config/templates/',
)({
  component: TemplatesConfigPage,
});

function TemplatesConfigPage() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { i18n } = useLingui();
  const search = Route.useSearch();
  const updateSearch = useUpdateSearch<typeof search>();
  const debouncedSearch = search.q ?? '';
  const [cloneDialogOpen, setCloneDialogOpen] = useState(false);
  const [templateToClone, setTemplateToClone] = useState<z.infer<
    typeof TemplateSchema
  > | null>(null);
  const [cloneName, setCloneName] = useState('');

  // Streamer edits change each card's usage count without touching this key,
  // so the cached list is only good for the pickers.
  const {
    data: templates,
    isLoading,
    error,
    refetch,
  } = useQuery({ ...templatesQueryOptions, refetchOnMount: 'always' });

  const cloneMutation = useMutation({
    mutationFn: cloneTemplate,
    onSuccess: (cloned) => {
      toast.success(i18n._(msg`Template cloned successfully`));
      void queryClient.invalidateQueries({ queryKey: queryKeys.templates.all });
      void invalidateLintReport(queryClient);
      setCloneDialogOpen(false);
      setTemplateToClone(null);
      setCloneName('');
      void navigate({
        to: '/config/templates/$templateId',
        params: { templateId: cloned.id },
      });
    },
    onError: (error) =>
      toast.error(i18n._(msg`Failed to clone template: ${error.message}`)),
  });

  const filteredTemplates = useMemo(() => {
    if (!templates) return [];
    if (!debouncedSearch) return templates;
    const term = debouncedSearch.toLowerCase();
    return templates.filter((t) => t.name.toLowerCase().includes(term));
  }, [templates, debouncedSearch]);

  const handleEdit = (templateId: string) => {
    void navigate({
      to: '/config/templates/$templateId',
      params: { templateId },
    });
  };

  const handleClone = (template: z.infer<typeof TemplateSchema>) => {
    setTemplateToClone(template);
    setCloneName(`${template.name}_copy`);
    setCloneDialogOpen(true);
  };

  const handleCloneConfirm = () => {
    if (templateToClone && cloneName.trim()) {
      cloneMutation.mutate({
        data: { id: templateToClone.id, new_name: cloneName.trim() },
      });
    }
  };

  return (
    <div className="space-y-6">
      <SettingsCard
        title={<Trans>Templates</Trans>}
        description={
          <Trans>
            Reusable recording, engine, and post-processing presets shared
            across streamers.
          </Trans>
        }
        icon={LayoutTemplate}
        tone="hero"
        badge={
          <Badge variant="secondary" className="text-xs font-mono h-5 px-2">
            {filteredTemplates.length}
          </Badge>
        }
        action={
          <div className="flex flex-wrap items-center gap-2.5 w-full @lg:w-auto shrink-0">
            <SearchInput
              defaultValue={debouncedSearch}
              onSearch={(value) => updateSearch({ q: value || undefined })}
              placeholder={i18n._(msg`Search templates...`)}
              className="flex-1 min-w-[200px] @lg:w-60"
            />
            <Button asChild className="gap-2 shrink-0">
              <Link to="/config/templates/create">
                <Plus className="w-4 h-4" />
                <Trans>Create</Trans>
              </Link>
            </Button>
          </div>
        }
      />

      <AnimatePresence mode="wait">
        {error && !templates ? (
          <QueryError
            key="error"
            title={<Trans>Failed to load templates</Trans>}
            error={error}
            onRetry={() => void refetch()}
          />
        ) : isLoading ? (
          <motion.div
            key="loading"
            initial={false}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0, transition: { duration: 0.1 } }}
            className={cn(COMPACT_CARD_GRID, 'gap-6')}
          >
            {[1, 2, 3, 4].map((i) => (
              <CardSkeleton key={i} />
            ))}
          </motion.div>
        ) : filteredTemplates.length > 0 ? (
          <motion.div
            key="list"
            className={cn(COMPACT_CARD_GRID, 'gap-6')}
            variants={containerVariants}
            initial="hidden"
            animate="visible"
            exit="exit"
          >
            {filteredTemplates.map((template) => (
              <motion.div key={template.id} variants={itemVariants}>
                <TemplateCard
                  template={template}
                  onEdit={() => handleEdit(template.id)}
                  onClone={() => handleClone(template)}
                />
              </motion.div>
            ))}
          </motion.div>
        ) : (
          <PageEmptyState
            key="empty"
            icon={LayoutTemplate}
            title={
              debouncedSearch ? (
                <Trans>No templates found</Trans>
              ) : (
                <Trans>No templates yet</Trans>
              )
            }
            help={
              debouncedSearch ? (
                <Trans>Try adjusting your search.</Trans>
              ) : (
                <Trans>
                  Create a template to define reusable download configurations.
                </Trans>
              )
            }
            action={
              !debouncedSearch && (
                <Link to="/config/templates/create">
                  <Button className="gap-2">
                    <Plus className="w-4 h-4" />
                    <Trans>Create Template</Trans>
                  </Button>
                </Link>
              )
            }
          />
        )}
      </AnimatePresence>

      {/* Clone Dialog */}
      <Dialog open={cloneDialogOpen} onOpenChange={setCloneDialogOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              <Trans>Clone Template</Trans>
            </DialogTitle>
            <DialogDescription>
              <Trans>
                Create a copy of "{templateToClone?.name}" with a new name.
              </Trans>
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-4 py-4">
            <div className="grid gap-2">
              <Label htmlFor="clone-name">
                <Trans>New Template Name</Trans>
              </Label>
              <Input
                id="clone-name"
                value={cloneName}
                onChange={(e) => setCloneName(e.target.value)}
                placeholder={i18n._(msg`Enter a unique name`)}
              />
            </div>
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setCloneDialogOpen(false)}>
              <Trans>Cancel</Trans>
            </Button>
            <Button
              onClick={handleCloneConfirm}
              disabled={!cloneName.trim() || cloneMutation.isPending}
            >
              {cloneMutation.isPending ? (
                <Trans>Cloning...</Trans>
              ) : (
                <Trans>Clone</Trans>
              )}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
