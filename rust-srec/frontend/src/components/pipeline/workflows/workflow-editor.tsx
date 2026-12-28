import { useForm, type Resolver } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { motion } from 'motion/react';
import {
  ArrowLeft,
  Workflow,
  Save,
  Settings2,
  ShieldCheck,
} from 'lucide-react';
import { useNavigate } from '@tanstack/react-router';
import { useCallback, useMemo, useState } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';

import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';

import { validateDagDefinition } from '@/server/functions/pipeline';
import { reportValidation } from './validation-feedback';
import { toast } from 'sonner';
import {
  DagStepDefinitionSchema,
  STAGES,
  type DagStepDefinition,
  type PipelinePreset,
  type Stage,
} from '@/api/schemas';
import { SegmentedChoice } from '@/components/ui/segmented-choice';
import { SimulateButton } from '@/components/pipeline/simulation/simulate-button';
import type { SimulatedStages } from '@/components/pipeline/simulation/use-simulation';
import { STAGE_LABELS } from '@/components/pipeline/stage-fit';
import { useWorkflowSteps } from './use-workflow-steps';
import {
  WorkflowStepLibrary,
  WorkflowStructurePanel,
} from './workflow-structure-panel';
import { MissingToolsBanner } from './missing-tools-banner';
import { useStageValidation } from './use-stage-validation';
import { StepUsageCallout } from '../step-usage';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { zodError } from '@/lib/zod-i18n';

const workflowSchema = z.object({
  name: z.string().min(1, zodError(msg`Name is required`)),
  description: z.string().optional(),
  steps: z
    .array(DagStepDefinitionSchema)
    .min(1, zodError(msg`At least one step is required`)),
});

type WorkflowFormData = z.infer<typeof workflowSchema>;

interface WorkflowEditorProps {
  initialData?: PipelinePreset;
  title: React.ReactNode;
  onSubmit: (data: WorkflowFormData) => void;
  isUpdating?: boolean;
}

export function WorkflowEditor({
  initialData,
  title,
  onSubmit,
  isUpdating,
}: WorkflowEditorProps) {
  const { i18n } = useLingui();
  const navigate = useNavigate();
  const [isValidating, setIsValidating] = useState(false);

  const initialSteps = initialData?.dag?.steps || [];

  const form = useForm<WorkflowFormData>({
    resolver: zodResolver(workflowSchema) as Resolver<WorkflowFormData>,
    defaultValues: {
      name: initialData?.name || '',
      description: initialData?.description || '',
      steps: initialSteps,
    },
  });

  const steps = form.watch('steps');

  const handleChange = useCallback(
    (nextSteps: DagStepDefinition[]) => {
      form.setValue('steps', nextSteps, { shouldDirty: true });
    },
    [form],
  );

  const controller = useWorkflowSteps({ steps, onChange: handleChange });
  const issues = useStageValidation(steps);

  // A workflow runs at whatever stage a configuration uses it for.
  const [simulatedStage, setSimulatedStage] = useState<Stage>(
    initialData?.compatible_stages?.at(-1) ?? 'session',
  );
  const simulatedStages = useMemo<SimulatedStages>(
    () => ({ segment: [], paired: [], session: [], [simulatedStage]: steps }),
    [simulatedStage, steps],
  );

  const handleValidate = async () => {
    const data = form.getValues();
    if (data.steps.length === 0) {
      toast.error(i18n._(msg`Add at least one step`));
      return;
    }

    setIsValidating(true);
    try {
      const result = await validateDagDefinition({
        data: { dag: { name: data.name, steps: data.steps } },
      });

      reportValidation(i18n, result, { announceSuccess: true });
    } catch (error) {
      console.error(error);
      toast.error(i18n._(msg`Validation service unavailable`));
    } finally {
      setIsValidating(false);
    }
  };

  return (
    <div className="min-h-screen flex flex-col">
      {/* Header */}
      <div className="border-b border-border/40">
        <div className="max-w-[1600px] mx-auto px-4 md:px-8 py-3 flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
          <div className="flex items-center gap-4">
            <Button
              variant="ghost"
              size="icon"
              onClick={() => navigate({ to: '/pipeline/workflows' })}
              className="shrink-0 rounded-full hover:bg-muted/60"
              aria-label={i18n._(msg`Back to workflows`)}
            >
              <ArrowLeft className="h-5 w-5" />
            </Button>
            <div className="flex items-center gap-3">
              <div className="p-2 rounded-xl bg-gradient-to-br from-primary/20 to-primary/5 ring-1 ring-primary/10">
                <Workflow className="h-5 w-5 text-primary" />
              </div>
              <div>
                <h1 className="text-lg font-semibold tracking-tight">
                  {title}
                </h1>
                <p className="text-xs text-muted-foreground mr-6">
                  <Trans>Build reusable post-processing steps</Trans>
                </p>
              </div>
            </div>
          </div>
          <div className="flex items-center gap-2">
            <SimulateButton
              disabled={steps.length === 0}
              stages={simulatedStages}
              controls={
                <SegmentedChoice
                  name="simulated-stage"
                  aria-label={i18n._(msg`When the workflow runs`)}
                  value={simulatedStage}
                  onChange={setSimulatedStage}
                  options={STAGES.map((stage) => ({
                    value: stage,
                    label: i18n._(STAGE_LABELS[stage]),
                  }))}
                />
              }
            />
            <Button
              variant="outline"
              size="sm"
              onClick={handleValidate}
              disabled={isValidating}
              className="hidden sm:flex"
            >
              {isValidating ? (
                <span className="animate-spin mr-2">⏳</span>
              ) : (
                <ShieldCheck className="h-4 w-4 mr-2" />
              )}
              <Trans>Validate</Trans>
            </Button>
            <Button
              onClick={form.handleSubmit(onSubmit)}
              disabled={isUpdating || !form.formState.isDirty}
              className="gap-2 shadow-lg shadow-primary/20"
            >
              <Save className="h-4 w-4" />
              {isUpdating ? (
                <Trans>Saving...</Trans>
              ) : (
                <Trans>Save Workflow</Trans>
              )}
            </Button>
          </div>
        </div>
      </div>

      <div className="@container flex-1 max-w-[1600px] mx-auto w-full px-4 md:px-8 py-8 space-y-6">
        {initialData && <StepUsageCallout users={initialData.used_by} />}
        <Form {...form}>
          <UnsavedChangesGuard when={form.formState.isDirty && !isUpdating} />
          <form
            onSubmit={form.handleSubmit(onSubmit)}
            className="grid grid-cols-1 @3xl:grid-cols-12 gap-8 h-full"
          >
            {/* Left Column: Basic Info & Toolbox */}
            <div className="@3xl:col-span-4 min-w-0 space-y-6">
              <motion.div
                initial={{ opacity: 0, x: -20 }}
                animate={{ opacity: 1, x: 0 }}
                className={cn(
                  cardSurfaceVariants(),
                  'relative overflow-hidden',
                )}
              >
                <div className="p-6 space-y-6">
                  <div className="flex items-center gap-2 pb-2 border-b border-border/40">
                    <Settings2 className="h-4 w-4 text-primary" />
                    <h3 className="font-medium tracking-tight">
                      <Trans>Configuration</Trans>
                    </h3>
                  </div>

                  <FormField
                    control={form.control}
                    name="name"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel className="text-xs uppercase tracking-wider text-muted-foreground font-semibold">
                          <Trans>Name</Trans>
                        </FormLabel>
                        <FormControl>
                          <Input
                            placeholder={i18n._(msg`e.g., Standard Processing`)}
                            className="bg-muted/30 border-border/40 focus:bg-background/50 transition-colors"
                            {...field}
                          />
                        </FormControl>
                        <FormMessage />
                      </FormItem>
                    )}
                  />

                  <FormField
                    control={form.control}
                    name="description"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel className="text-xs uppercase tracking-wider text-muted-foreground font-semibold">
                          <Trans>Description</Trans>
                        </FormLabel>
                        <FormControl>
                          <Textarea
                            placeholder={i18n._(
                              msg`Describe what this workflow does...`,
                            )}
                            className="resize-none bg-muted/30 border-border/40 focus:bg-background/50 transition-colors min-h-[120px]"
                            {...field}
                          />
                        </FormControl>
                        <FormMessage />
                      </FormItem>
                    )}
                  />
                </div>
              </motion.div>

              <WorkflowStepLibrary controller={controller} />
            </div>

            {/* Right Column: Steps Visualizer */}
            <div className="@3xl:col-span-8 min-w-0 flex flex-col h-full min-h-[600px] space-y-4">
              <MissingToolsBanner issues={issues} />
              <WorkflowStructurePanel
                controller={controller}
                variant="standalone"
                issues={issues}
                className="flex flex-col flex-1 min-h-0 space-y-4"
              />
            </div>
          </form>
        </Form>
      </div>
    </div>
  );
}
