import type { UseFormReturn } from 'react-hook-form';
import {
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Settings2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { JobPreset } from '@/api/schemas';
import {
  getCategoryName,
  isDefaultPreset,
  PRESET_CATEGORY_NAMES,
} from '../default-presets-i18n';
import type { PresetFormValues } from '../preset-editor';
import { PROCESSOR_META } from '../../constants';
import { defaultCategoryForProcessor } from '../../preset-summary';
import {
  getProcessorDefinition,
  getProcessorFormValues,
} from '../processors/registry';
import {
  PROCESSOR_INPUT,
  PROCESSOR_SELECT_TRIGGER,
} from '../processors/processor-form-layout';
import { cn } from '@/lib/utils';

interface PresetMetaFieldsProps {
  form: UseFormReturn<PresetFormValues>;
  /** Present when editing an existing preset; absent when creating one. */
  initialData?: JobPreset | null;
}

const PROCESSOR_OPTIONS = Object.entries(PROCESSOR_META).map(([id, meta]) => ({
  id,
  ...meta,
}));

const META_LABEL_CLASS = 'text-xs font-medium text-foreground/85';

/**
 * Compact multi-column metadata grid rendered inside the preset hero drawer
 * (open by default when creating a preset, toggleable when editing one).
 */
export function PresetMetaFields({ form, initialData }: PresetMetaFieldsProps) {
  const { i18n } = useLingui();
  const currentProcessor = form.watch('processor');
  const isDefault = Boolean(initialData && isDefaultPreset(initialData.id));
  const selectedOption = PROCESSOR_OPTIONS.find(
    (opt) => opt.id === currentProcessor,
  );
  const CurrentIcon = selectedOption?.icon ?? Settings2;

  const handleProcessorChange = (value: string) => {
    // Radix's hidden native select can emit an empty value while reset() registers its options.
    if (!value) return;

    form.setValue('processor', value, { shouldDirty: true });
    form.setValue(
      'config',
      getProcessorFormValues(getProcessorDefinition(value)),
      { shouldDirty: true },
    );

    if (
      !initialData &&
      !form.getFieldState('category', form.formState).isDirty
    ) {
      const suggested = defaultCategoryForProcessor(value);
      if (suggested) {
        form.setValue('category', suggested);
      }
    }
  };

  return (
    <div className="grid grid-cols-1 @xl:grid-cols-3 gap-4">
      <FormField
        control={form.control}
        name="processor"
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <FormLabel className={META_LABEL_CLASS}>
              <Trans>Action</Trans>
            </FormLabel>
            <Select
              onValueChange={handleProcessorChange}
              value={field.value ?? ''}
              disabled={Boolean(initialData)}
            >
              <FormControl>
                <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                  <div className="flex items-center gap-2 truncate">
                    <CurrentIcon className="size-3.5 shrink-0 text-primary" />
                    {selectedOption ? (
                      <span className="truncate text-sm">
                        {i18n._(selectedOption.label)}
                      </span>
                    ) : (
                      <SelectValue placeholder={i18n._(msg`Select type`)} />
                    )}
                  </div>
                </SelectTrigger>
              </FormControl>
              <SelectContent>
                {PROCESSOR_OPTIONS.map((option) => (
                  <SelectItem key={option.id} value={option.id}>
                    <div className="flex items-center gap-2">
                      <option.icon className="size-4 text-muted-foreground" />
                      <span>{i18n._(option.label)}</span>
                    </div>
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <FormMessage />
          </FormItem>
        )}
      />

      <FormField
        control={form.control}
        name="id"
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <FormLabel className={META_LABEL_CLASS}>
              <Trans>ID</Trans>
            </FormLabel>
            <div className="relative">
              <FormControl>
                <Input
                  {...field}
                  placeholder={i18n._(msg`e.g. remux-h264`)}
                  disabled={Boolean(initialData)}
                  className={cn(PROCESSOR_INPUT, 'pl-7 font-mono text-xs')}
                />
              </FormControl>
              <span
                aria-hidden="true"
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 font-mono text-xs text-muted-foreground/60"
              >
                #
              </span>
            </div>
            <FormMessage />
          </FormItem>
        )}
      />

      <FormField
        control={form.control}
        name="name"
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <FormLabel className={META_LABEL_CLASS}>
              <Trans>Name</Trans>
            </FormLabel>
            <FormControl>
              <Input
                {...field}
                placeholder={i18n._(msg`e.g. Remux to H.264`)}
                className={PROCESSOR_INPUT}
              />
            </FormControl>
            <FormMessage />
          </FormItem>
        )}
      />

      <FormField
        control={form.control}
        name="category"
        render={({ field }) => {
          const selectedCategoryName = field.value
            ? getCategoryName(field.value, i18n)
            : '';
          return (
            <FormItem className="gap-1.5">
              <FormLabel className={META_LABEL_CLASS}>
                <Trans>Category</Trans>
              </FormLabel>
              <Select
                onValueChange={field.onChange}
                value={field.value || ''}
                key={field.value || 'empty'}
              >
                <FormControl>
                  <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                    {selectedCategoryName ? (
                      <span className="truncate text-sm">
                        {selectedCategoryName}
                      </span>
                    ) : (
                      <SelectValue placeholder={i18n._(msg`Select category`)} />
                    )}
                  </SelectTrigger>
                </FormControl>
                <SelectContent>
                  {Object.keys(PRESET_CATEGORY_NAMES).map((catId) => (
                    <SelectItem key={catId} value={catId}>
                      {getCategoryName(catId, i18n)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <FormMessage />
            </FormItem>
          );
        }}
      />

      <FormField
        control={form.control}
        name="description"
        render={({ field }) => (
          <FormItem className="gap-1.5 @xl:col-span-2">
            <div className="flex items-center justify-between gap-2">
              <FormLabel className={META_LABEL_CLASS}>
                <Trans>Description</Trans>
              </FormLabel>
              {isDefault && (
                <span className="text-[11px] text-muted-foreground">
                  <Trans>Managed by the system</Trans>
                </span>
              )}
            </div>
            <FormControl>
              <Input
                {...field}
                disabled={isDefault}
                placeholder={
                  isDefault
                    ? i18n._(msg`Description is managed by the system`)
                    : i18n._(msg`Optional description for this preset`)
                }
                className={cn(
                  PROCESSOR_INPUT,
                  isDefault && 'cursor-not-allowed opacity-70',
                )}
              />
            </FormControl>
            <FormMessage />
          </FormItem>
        )}
      />
    </div>
  );
}
