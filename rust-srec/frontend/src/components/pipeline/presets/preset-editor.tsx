import { z } from 'zod';
import { useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { JobPresetSchema } from '@/api/schemas';
import { Form } from '@/components/ui/form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { useMemo, useEffect } from 'react';
import { toast } from 'sonner';
import { PresetMetaForm } from './editor/preset-meta-form';
import { PresetConfigForm } from './editor/preset-config-form';
import { PresetSaveFab } from './editor/preset-save-fab';
import {
  getProcessorDefinition,
  getProcessorFormValues,
} from './processors/registry';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { isDefaultPreset } from './default-presets-i18n';
import { StepUsageCallout } from '../step-usage';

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
    defaultValues: {
      id: '',
      name: '',
      description: '',
      category: '',
      processor: 'remux',
      config: getProcessorFormValues(getProcessorDefinition('remux')),
    },
  });
  useEffect(() => {
    if (initialData) {
      form.reset({
        id: initialData.id,
        name: initialData.name,
        description: initialData.description || '',
        category: initialData.category || '',
        processor: initialData.processor,
        config: getProcessorFormValues(
          getProcessorDefinition(initialData.processor),
          initialData.config,
        ),
      });
    }
  }, [initialData, form]);

  const currentProcessor = form.watch('processor');
  const { isDirty } = form.formState;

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
    <div className="min-h-screen pb-20 pt-4">
      <div className="max-w-6xl mx-auto p-4 md:p-6 relative space-y-6">
        {initialData && (
          <StepUsageCallout
            kind="preset"
            users={initialData.used_by}
            isBuiltIn={isDefaultPreset(initialData.id)}
            onDuplicate={onDuplicate}
            isDuplicating={isDuplicating}
          />
        )}
        <Form {...form}>
          <UnsavedChangesGuard when={isDirty && !isUpdating} />
          {/* Two columns only when the editor itself is wide enough: the app sidebar takes a share
              of the viewport that a breakpoint cannot see. The query container wraps only the
              form, so the fixed save button is never inside it. */}
          <div className="@container">
            <form className="grid grid-cols-1 @3xl:grid-cols-12 gap-6 @3xl:gap-8 items-start">
              {/* Left Column: Meta Info */}
              <div className="@3xl:col-span-4 min-w-0 space-y-6">
                <PresetMetaForm
                  form={form}
                  initialData={initialData}
                  title={title}
                />
              </div>

              {/* Right Column: Configuration */}
              <div className="@3xl:col-span-8 min-w-0 space-y-6">
                <PresetConfigForm
                  form={form}
                  currentProcessor={currentProcessor}
                />
              </div>
            </form>
          </div>
        </Form>

        <PresetSaveFab
          isDirty={isDirty}
          isUpdating={isUpdating}
          onSave={handleSave}
        />
      </div>
    </div>
  );
}
