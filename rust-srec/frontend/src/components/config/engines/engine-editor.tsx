import { memo } from 'react';
import { useForm, useWatch } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { motion } from 'motion/react';
import { toast } from 'sonner';
import { queryKeys } from '@/api/query-keys';
import { errorMessage } from '@/lib/api-error';
import {
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Cpu, Database, Radio, Tag, Terminal } from 'lucide-react';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  SettingsCard,
  SettingsEditorActions,
} from '@/components/config/settings-card';
import {
  EngineConfigSchema,
  type EngineType,
  CreateEngineRequestSchema,
  UpdateEngineRequestSchema,
  engineConfigFormValue,
} from '@/api/schemas';
import { createEngine, updateEngine } from '@/server/functions';
import { SaveFab } from '@/components/shared/save-fab';
import { FfmpegForm } from './forms/ffmpeg-form';
import { StreamlinkForm } from './forms/streamlink-form';
import { MesioForm } from './forms/mesio-form';
import { Badge } from '@/components/ui/badge';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';

interface EngineEditorProps {
  engine?: z.infer<typeof EngineConfigSchema>;
  onSuccess: () => void;
}

interface EngineFormProps {
  defaultValues: z.infer<typeof CreateEngineRequestSchema>;
  isEdit: boolean;
  engineId?: string;
  onSuccess: () => void;
}

const ENGINE_NAMES: Record<string, string> = {
  FFMPEG: 'FFmpeg',
  STREAMLINK: 'Streamlink',
  MESIO: 'Mesio',
};

const ENGINE_ICONS = {
  FFMPEG: Terminal,
  STREAMLINK: Radio,
  MESIO: Database,
} as const;

function toEngineFormValues(
  engine?: z.infer<typeof EngineConfigSchema>,
): z.infer<typeof CreateEngineRequestSchema> {
  return engine
    ? {
        name: engine.name,
        engine_type: engine.engine_type,
        config: engineConfigFormValue(engine.engine_type, engine.config),
      }
    : {
        name: '',
        engine_type: 'FFMPEG',
        config: engineConfigFormValue('FFMPEG', {}),
      };
}

function EngineSettingsTitle({ engineType }: { engineType: string }) {
  const engine = ENGINE_NAMES[engineType] ?? engineType;
  return <Trans>{engine} Settings</Trans>;
}

const EngineConfigCard = memo(function EngineConfigCard({
  engineType,
}: {
  engineType: EngineType;
}) {
  const Icon = ENGINE_ICONS[engineType] ?? Cpu;

  return (
    <SettingsCard
      title={<EngineSettingsTitle engineType={engineType} />}
      description={
        <Trans>Configure granular options for the selected engine.</Trans>
      }
      icon={Icon}
    >
      {engineType === 'FFMPEG' && <FfmpegForm />}
      {engineType === 'STREAMLINK' && <StreamlinkForm />}
      {engineType === 'MESIO' && <MesioForm />}
    </SettingsCard>
  );
});

function EngineForm({
  defaultValues,
  isEdit,
  engineId,
  onSuccess,
}: EngineFormProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();

  const form = useForm<z.infer<typeof CreateEngineRequestSchema>>({
    resolver: zodResolver(CreateEngineRequestSchema),
    defaultValues,
  });

  const engineType = useWatch({
    control: form.control,
    name: 'engine_type',
  });

  const createMutation = useMutation({
    mutationFn: (data: z.infer<typeof CreateEngineRequestSchema>) =>
      createEngine({ data }),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: queryKeys.engines.all });
      onSuccess();
    },
    onError: (error) => {
      toast.error(errorMessage(error, i18n._(msg`Failed to create engine`)));
    },
  });

  const updateMutation = useMutation({
    mutationFn: (data: z.infer<typeof UpdateEngineRequestSchema>) =>
      updateEngine({ data: { id: engineId!, data } }),
    onSuccess: (saved) => {
      queryClient.setQueryData(queryKeys.engines.detail(engineId!), saved);
      void queryClient.invalidateQueries({ queryKey: queryKeys.engines.all });
      onSuccess();
    },
    onError: (error) => {
      toast.error(errorMessage(error, i18n._(msg`Failed to update engine`)));
    },
  });

  const onSubmit = (data: z.infer<typeof CreateEngineRequestSchema>) => {
    if (isEdit) {
      updateMutation.mutate(data, {
        onSuccess: (saved) => {
          form.reset(toEngineFormValues(saved));
        },
      });
    } else {
      createMutation.mutate(data);
    }
  };

  const isSubmitting = createMutation.isPending || updateMutation.isPending;
  const HeaderIcon = ENGINE_ICONS[engineType] ?? Cpu;
  const engineTypeLabel = ENGINE_NAMES[engineType] ?? engineType;

  return (
    <Form {...form}>
      <UnsavedChangesGuard when={form.formState.isDirty && !isSubmitting} />
      <form
        id="engine-form"
        onSubmit={form.handleSubmit(onSubmit)}
        className="space-y-6 pb-12 md:pb-0"
      >
        <SettingsCard
          title={
            isEdit
              ? defaultValues.name || i18n._(msg`Edit Engine`)
              : i18n._(msg`Create Engine`)
          }
          description={
            isEdit ? (
              <Trans>Configure download engine parameters</Trans>
            ) : (
              <Trans>Set up a new download tool configuration</Trans>
            )
          }
          icon={HeaderIcon}
          tone="hero"
          badge={
            <Badge variant="secondary" className="font-mono text-[11px] h-5">
              {engineTypeLabel}
            </Badge>
          }
          action={
            <SettingsEditorActions
              backTo="/config/engines"
              isSaving={isSubmitting}
              submitLabel={
                isEdit ? <Trans>Save Changes</Trans> : <Trans>Create</Trans>
              }
            />
          }
        />

        {/* Basic Info Card */}
        <SettingsCard
          title={<Trans>Basic Information</Trans>}
          description={<Trans>Identity and type of the engine.</Trans>}
          icon={Tag}
        >
          <div className="grid gap-6 @md:grid-cols-2">
            <FormField
              control={form.control}
              name="name"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Engine Name</Trans>
                  </ConfigFieldLabel>
                  <FormControl>
                    <Input
                      className={CONFIG_INPUT}
                      placeholder={i18n._(msg`e.g. High Quality Streamlink`)}
                      {...field}
                    />
                  </FormControl>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>
                      A unique and descriptive name for this configuration.
                    </Trans>
                  </FormDescription>
                  <FormMessage />
                </FormItem>
              )}
            />

            <FormField
              control={form.control}
              name="engine_type"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Engine Type</Trans>
                  </ConfigFieldLabel>
                  <Select
                    onValueChange={(value) => {
                      field.onChange(value);
                      // Another type's settings do not carry over; an empty configuration uses
                      // the new engine's defaults.
                      form.setValue(
                        'config',
                        engineConfigFormValue(value as EngineType, {}),
                      );
                    }}
                    value={field.value}
                  >
                    <FormControl>
                      <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                        <SelectValue placeholder={i18n._(msg`Select type`)} />
                      </SelectTrigger>
                    </FormControl>
                    <SelectContent className={CONFIG_SELECT_CONTENT}>
                      <SelectItem value="FFMPEG">
                        <div className="flex items-center gap-2">
                          <Terminal className="w-4 h-4 text-emerald-500" />
                          <span className="font-medium">FFmpeg</span>
                        </div>
                      </SelectItem>
                      <SelectItem value="STREAMLINK">
                        <div className="flex items-center gap-2">
                          <Radio className="w-4 h-4 text-sky-500" />
                          <span className="font-medium">Streamlink</span>
                        </div>
                      </SelectItem>
                      <SelectItem value="MESIO">
                        <div className="flex items-center gap-2">
                          <Database className="w-4 h-4 text-indigo-500" />
                          <span className="font-medium">Mesio</span>
                        </div>
                      </SelectItem>
                    </SelectContent>
                  </Select>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>The underlying tool used for downloading.</Trans>
                  </FormDescription>
                  <FormMessage />
                </FormItem>
              )}
            />
          </div>
        </SettingsCard>

        <EngineConfigCard engineType={engineType} />

        {/* Mobile only: on wider screens the header carries its own save button. */}
        <SaveFab
          isSaving={isSubmitting}
          formId="engine-form"
          label={
            isEdit ? <Trans>Save changes</Trans> : <Trans>Create engine</Trans>
          }
          className="md:hidden"
        />
      </form>
    </Form>
  );
}

export function EngineEditor({ engine, onSuccess }: EngineEditorProps) {
  const isEdit = !!engine;
  const defaultValues = toEngineFormValues(engine);

  return (
    <motion.div
      initial={{ opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.25 }}
    >
      <EngineForm
        key={engine?.id || 'new'}
        defaultValues={defaultValues}
        isEdit={isEdit}
        engineId={engine?.id}
        onSuccess={onSuccess}
      />
    </motion.div>
  );
}
