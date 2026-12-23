import { queryKeys } from '@/api/query-keys';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Filter as FilterIcon, Loader2, SlidersHorizontal } from 'lucide-react';
import { ConfigSectionHeading } from '@/components/config/shared/config-field';
import { Button } from '@/components/ui/button';
import { Form } from '@/components/ui/form';
import { type SubmitHandler, useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import {
  CreateFilterRequestSchema,
  FilterSchema,
  type FilterType,
  normalizeFilterConfigForType,
} from '../../api/schemas';
import { createFilter, updateFilter } from '@/server/functions';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { FilterTypeSelector } from './forms/FilterTypeSelector';
import { TimeBasedFilterForm } from './forms/TimeBasedFilterForm';
import { KeywordFilterForm } from './forms/KeywordFilterForm';
import { CategoryFilterForm } from './forms/CategoryFilterForm';
import { CronFilterForm } from './forms/CronFilterForm';
import { RegexFilterForm } from './forms/RegexFilterForm';
import { useEffect, useMemo } from 'react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { I18n } from '@lingui/core';

type FormInput = z.input<typeof CreateFilterRequestSchema>;
type FormOutput = z.infer<typeof CreateFilterRequestSchema>;
/** Union of the per-type config shapes the form can hold. */
type FilterConfigInput = FormInput['config'];

type Filter = z.infer<typeof FilterSchema>;

/**
 * The request schema plus the time-window checks the backend also enforces, and a check
 * that a category filter names a category, as an empty one lets every stream through.
 * Kept out of the shared schema so saved filters that predate the checks still render.
 */
export function getFilterFormSchema(i18n: I18n) {
  return CreateFilterRequestSchema.superRefine((data, ctx) => {
    if (
      data.filter_type === 'CATEGORY' &&
      data.config.categories.length === 0
    ) {
      ctx.addIssue({
        code: 'custom',
        path: ['config', 'categories'],
        message: i18n._(msg`Add at least one category.`),
      });
    }
    if (data.filter_type !== 'TIME_BASED') return;
    const { days_of_week, start_time, end_time } = data.config;
    if (days_of_week.length === 0) {
      ctx.addIssue({
        code: 'custom',
        path: ['config', 'days_of_week'],
        message: i18n._(msg`Select at least one day.`),
      });
    }
    if (start_time === end_time) {
      ctx.addIssue({
        code: 'custom',
        path: ['config', 'end_time'],
        message: i18n._(msg`End time must differ from start time.`),
      });
    }
  });
}

interface FilterDialogProps {
  streamerId: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  filterToEdit?: Filter | null;
}

export function FilterDialog({
  streamerId,
  open,
  onOpenChange,
  filterToEdit,
}: FilterDialogProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const isEditing = !!filterToEdit;

  const formSchema = useMemo(() => getFilterFormSchema(i18n), [i18n]);
  const form = useForm<FormInput, any, FormOutput>({
    resolver: zodResolver(formSchema),
    defaultValues: {
      filter_type: 'KEYWORD',
      config: { include: [], exclude: [] },
    },
  });

  // Reset/Populate form when opening/editing
  useEffect(() => {
    if (open) {
      if (filterToEdit) {
        // We need to parse the config if it's coming from the API (it's already parsed object though)
        // But we need to ensure it matches the schema expected by the form for that type.
        // The API returns config as `any` (or `Value`), so we pass it directly.
        // We need to valid cast filter_type string to enum.
        const filterType = filterToEdit.filter_type as FilterType;
        const normalizedConfig = normalizeFilterConfigForType(
          filterType,
          filterToEdit.config,
        );
        // The response schema keeps `config` permissive; normalization above is
        // what pairs it with the selected type.
        form.reset({
          filter_type: filterType,
          config: normalizedConfig,
        } as FormInput);
      } else {
        form.reset({
          filter_type: 'KEYWORD',
          config: { include: [], exclude: [] },
        });
      }
    }
  }, [open, filterToEdit, form]);

  // Watch filter type to switch sub-forms
  const filterType = form.watch('filter_type');

  // Reset config when filter type changes (if not initial edit load)
  // Actually, handling this cleanly is tricky.
  // If user switches type, the config structure becomes invalid for the new type.
  // We should probably set default config for the new type.
  useEffect(() => {
    const subscription = form.watch((value, { name }) => {
      if (name === 'filter_type') {
        const type = value.filter_type;
        let defaultConfig: FilterConfigInput = { include: [], exclude: [] };
        switch (type) {
          case 'TIME_BASED':
            defaultConfig = {
              days_of_week: [],
              start_time: '00:00:00',
              end_time: '23:59:59',
              timezone: 'UTC',
            };
            break;
          case 'KEYWORD':
            defaultConfig = {
              include: [],
              exclude: [],
            };
            break;
          case 'CATEGORY':
            defaultConfig = { categories: [] };
            break;
          case 'CRON':
            defaultConfig = { expression: '* * * * * *', timezone: 'UTC' };
            break;
          case 'REGEX':
            defaultConfig = {
              pattern: '',
              exclude: false,
              case_insensitive: false,
            };
            break;
        }
        form.setValue('config', defaultConfig);
        form.clearErrors('config');
      }
    });
    return () => subscription.unsubscribe();
  }, [form]);

  const createMutation = useMutation({
    mutationFn: (data: z.infer<typeof CreateFilterRequestSchema>) =>
      createFilter({ data: { streamerId, data } }),
    onSuccess: () => {
      toast.success(i18n._(msg`Filter created successfully`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.streamers.filters(streamerId),
      });
      onOpenChange(false);
    },
    onError: (error: Error) => {
      toast.error(error.message || i18n._(msg`Failed to create filter`));
    },
  });

  const updateMutation = useMutation({
    mutationFn: (data: z.infer<typeof CreateFilterRequestSchema>) =>
      updateFilter({ data: { streamerId, filterId: filterToEdit!.id, data } }),
    onSuccess: () => {
      toast.success(i18n._(msg`Filter updated successfully`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.streamers.filters(streamerId),
      });
      onOpenChange(false);
    },
    onError: (error: Error) => {
      toast.error(error.message || i18n._(msg`Failed to update filter`));
    },
  });

  const onSubmit: SubmitHandler<FormOutput> = (data) => {
    if (isEditing) {
      updateMutation.mutate(data);
    } else {
      createMutation.mutate(data);
    }
  };

  const isSaving = createMutation.isPending || updateMutation.isPending;

  const renderSubForm = () => {
    switch (filterType) {
      case 'TIME_BASED':
        return <TimeBasedFilterForm />;
      case 'KEYWORD':
        return <KeywordFilterForm />;
      case 'CATEGORY':
        return <CategoryFilterForm />;
      case 'CRON':
        return <CronFilterForm />;
      case 'REGEX':
        return <RegexFilterForm />;
      default:
        return null;
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[85vh] max-w-2xl flex-col gap-0 overflow-hidden p-0">
        <DialogHeader className="shrink-0 border-b px-6 py-5">
          <div className="flex items-center gap-3">
            <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-primary/10">
              <FilterIcon className="h-5 w-5 text-primary" />
            </span>
            <div className="space-y-0.5 text-left">
              <DialogTitle className="text-base">
                {isEditing ? (
                  <Trans>Edit filter</Trans>
                ) : (
                  <Trans>New recording filter</Trans>
                )}
              </DialogTitle>
              <DialogDescription className="text-sm">
                <Trans>Choose when this streamer should be recorded.</Trans>
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>

        <div className="min-h-0 flex-1 overflow-y-auto">
          <Form {...form}>
            <form
              id="filter-form"
              // React propagates synthetic events up the React tree, not the DOM tree, so this
              // submit would otherwise reach any form that renders this dialog — the streamer
              // editor's form wraps its Filters tab, and would save and navigate away.
              onSubmit={(e) => {
                e.stopPropagation();
                void form.handleSubmit(onSubmit)(e);
              }}
              className="space-y-6 px-6 py-6"
            >
              <section className="space-y-4">
                <ConfigSectionHeading icon={FilterIcon}>
                  <Trans>Filter Type</Trans>
                </ConfigSectionHeading>
                <FilterTypeSelector />
              </section>

              <section className="space-y-4">
                <ConfigSectionHeading icon={SlidersHorizontal}>
                  <Trans>Settings</Trans>
                </ConfigSectionHeading>
                {renderSubForm()}
              </section>

              {/* Hidden submit button to ensure Enter key submission works reliably within dialog */}
              <button type="submit" className="hidden" aria-hidden="true" />
            </form>
          </Form>
        </div>

        <DialogFooter className="shrink-0 gap-2 border-t px-6 py-4">
          <Button
            type="button"
            variant="outline"
            onClick={() => onOpenChange(false)}
          >
            <Trans>Cancel</Trans>
          </Button>
          <Button
            type="submit"
            form="filter-form"
            disabled={isSaving}
            className="min-w-32"
          >
            {isSaving ? (
              <>
                <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                <Trans>Saving</Trans>
              </>
            ) : isEditing ? (
              <Trans>Save changes</Trans>
            ) : (
              <Trans>Create filter</Trans>
            )}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
