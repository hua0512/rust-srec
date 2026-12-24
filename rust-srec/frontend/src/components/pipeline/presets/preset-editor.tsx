import { useEffect, useMemo, useRef } from 'react';
import { z } from 'zod';
import { useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import type { Control, FieldValues } from 'react-hook-form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import { JobPresetSchema } from '@/api/schemas';
import { Form } from '@/components/ui/form';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { PresetHero } from './editor/preset-hero';
import { PresetActionBar } from './editor/preset-action-bar';
import { ProcessorConfigManager } from './processors/processor-config-manager';
import {
  getProcessorDefinition,
  getProcessorFormValues,
} from './processors/registry';

const BasePresetFormSchema = z.object({
  id: z.string().min(1),
  name: z.string().min(1),
  description: z.string().optional(),
  category: z.string().optional(),
  processor: z.string().min(1),
  config: z.any(),
});

export type PresetFormValues = z.infer<typeof BasePresetFormSchema>;

interface PresetEditorProps {
  initialData?: z.infer<typeof JobPresetSchema> | null;
  isUpdating?: boolean;
  onSubmit: (data: PresetFormValues) => void;
  title: React.ReactNode;
  onDuplicate?: () => void;
  isDuplicating?: boolean;
}

function buildInitialValues(
  initialData?: z.infer<typeof JobPresetSchema> | null,
): PresetFormValues {
  if (!initialData) {
    return {
      id: '',
      name: '',
      description: '',
      category: 'remux',
      processor: 'remux',
      config: getProcessorFormValues(getProcessorDefinition('remux')),
    };
  }
  return {
    id: initialData.id,
    name: initialData.name,
    description: initialData.description || '',
    category: initialData.category || '',
    processor: initialData.processor,
    config: getProcessorFormValues(
      getProcessorDefinition(initialData.processor),
      initialData.config,
    ),
  };
}

export function PresetEditor({
  initialData,
  isUpdating = false,
  onSubmit,
  title,
  onDuplicate,
  isDuplicating = false,
}: PresetEditorProps) {
  const { i18n } = useLingui();

  const PresetFormSchema = useMemo(
    () =>
      z.object({
        id: z.string().min(1, i18n._(msg`ID is required`)),
        name: z.string().min(1, i18n._(msg`Name is required`)),
        description: z.string().optional(),
        category: z.string().optional(),
        processor: z.string().min(1, i18n._(msg`Action is required`)),
        config: z.any(),
      }),
    [i18n],
  );

  const form = useForm<PresetFormValues>({
    resolver: zodResolver(PresetFormSchema),
    defaultValues: buildInitialValues(initialData),
  });

  // An untouched form follows what the server returns. Once edited, it keeps the edits when the
  // same preset is read again, and only another preset replaces them.
  const filledId = useRef(initialData?.id);
  useEffect(() => {
    if (!initialData) return;
    if (filledId.current === initialData.id && form.formState.isDirty) return;
    filledId.current = initialData.id;
    form.reset(buildInitialValues(initialData));
  }, [initialData, form]);

  const currentProcessor = form.watch('processor');
  const { isDirty } = form.formState;

  const handleDiscard = () => {
    form.reset(buildInitialValues(initialData));
  };

  const handleSave = form.handleSubmit((values) => {
    form.clearErrors('config');

    const definition = getProcessorDefinition(values.processor);
    if (definition) {
      const parsed = definition.schema.safeParse(values.config ?? {});
      if (!parsed.success) {
        toast.error(i18n._(msg`Fix configuration errors before saving`));

        for (const issue of parsed.error.issues) {
          const fieldPath = issue.path.length
            ? (`config.${issue.path.join('.')}` as const)
            : ('config' as const);
          form.setError(fieldPath, {
            type: 'manual',
            message: issue.message,
          });
        }

        return;
      }

      onSubmit({ ...values, config: parsed.data });
      return;
    }

    onSubmit(values);
  });

  return (
    <div className="min-h-screen pb-16 pt-4">
      <div className="mx-auto max-w-6xl space-y-5 p-4 md:px-6">
        <Form {...form}>
          <UnsavedChangesGuard when={isDirty && !isUpdating} />
          <form
            className="@container space-y-5"
            onSubmit={(event) => {
              event.preventDefault();
              void handleSave(event);
            }}
          >
            <PresetHero
              form={form}
              initialData={initialData}
              title={title}
              onDuplicate={onDuplicate}
              isDuplicating={isDuplicating}
            />

            <ProcessorConfigManager
              processorType={currentProcessor}
              // Each processor form in the registry is typed against its own config object and
              // addresses it relative to `pathPrefix`. That relation between a prefix and the
              // surrounding form is not expressible here, so the control crosses the boundary
              // under the base form type.
              control={form.control as unknown as Control<FieldValues>}
              pathPrefix="config"
            />

            <PresetActionBar
              isCreate={!initialData}
              isDirty={isDirty}
              isUpdating={isUpdating}
              onDiscard={handleDiscard}
              onSave={() => void handleSave()}
            />
          </form>
        </Form>
      </div>
    </div>
  );
}
