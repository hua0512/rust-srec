import { createLazyFileRoute } from '@tanstack/react-router';
import { useMutation, useQueryClient, useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { motion } from 'motion/react';
import type { I18n } from '@lingui/core';
import { useLingui } from '@lingui/react';
import { Plural, Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { toast } from 'sonner';
import { z } from 'zod';
import {
  ChevronLeft,
  Loader2,
  Rocket,
  FileText,
  User,
  Video,
  Info,
} from 'lucide-react';

import { queryKeys } from '@/api/query-keys';
import { fetchAllPages } from '@/server/all-pages';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { Card } from '@/components/ui/card';
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  createPipelineJob,
  listSessions,
  listStreamers,
} from '@/server/functions';
import { PipelineWorkflowEditor } from '@/components/pipeline/workflows/pipeline-workflow-editor';
import { DagStepDefinition } from '@/api/schemas';

const INPUT_PATHS_PLACEHOLDER = 'C:\\path1.flv\nC:\\path2.flv';

/** The paths in `text`, one per line, because a path may contain any other separator. */
function parseInputPaths(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line !== '');
}

// Zod stores validation messages as plain strings, so they are resolved
// against the active catalog when the schema is built.
const buildCreatePipelineSchema = (i18n: I18n) =>
  z.object({
    name: z.string().min(1, i18n._(msg`Pipeline name is required`)),
    session_id: z.string().min(1, i18n._(msg`Session ID is required`)),
    streamer_id: z.string().min(1, i18n._(msg`Streamer ID is required`)),
    input_paths: z
      .string()
      .refine(
        (text) => parseInputPaths(text).length > 0,
        i18n._(msg`At least one input path is required`),
      ),
    steps: z.array(z.any()).min(1, i18n._(msg`Add at least one step`)),
  });

type CreatePipelineForm = z.infer<ReturnType<typeof buildCreatePipelineSchema>>;

export const Route = createLazyFileRoute(
  '/_authed/_dashboard/pipeline/jobs/new',
)({
  component: CreatePipelineJobPage,
});

function CreatePipelineJobPage() {
  const navigate = Route.useNavigate();
  const queryClient = useQueryClient();
  const { i18n } = useLingui();

  const createPipelineSchema = useMemo(
    () => buildCreatePipelineSchema(i18n),
    [i18n],
  );

  const form = useForm<CreatePipelineForm>({
    resolver: zodResolver(createPipelineSchema),
    defaultValues: {
      name: '',
      session_id: '',
      streamer_id: '',
      input_paths: '',
      steps: [],
    },
  });

  const { data: sessionsData } = useQuery({
    queryKey: queryKeys.sessions.list({ limit: 100 }),
    queryFn: () => listSessions({ data: { limit: 100 } }),
  });

  const { data: streamers } = useQuery({
    queryKey: queryKeys.streamers.list({ all: true }),
    queryFn: () =>
      fetchAllPages(({ limit, offset }) =>
        listStreamers({ data: { limit, page: offset / limit + 1 } }),
      ),
  });

  const createMutation = useMutation({
    mutationFn: (values: CreatePipelineForm) => {
      const formattedPayload = {
        session_id: values.session_id,
        streamer_id: values.streamer_id,
        input_paths: parseInputPaths(values.input_paths),
        dag: {
          name: values.name,
          steps: values.steps,
        },
      };
      return createPipelineJob({ data: formattedPayload });
    },
    onSuccess: () => {
      toast.success(i18n._(msg`Pipeline job created successfully`));
      void queryClient.invalidateQueries({
        queryKey: queryKeys.pipeline.dags.lists(),
      });
      void navigate({ to: '/pipeline/jobs' });
    },
    onError: (error) => {
      toast.error(error.message || i18n._(msg`Failed to create pipeline job`));
    },
  });

  const onSubmit = (values: CreatePipelineForm) => {
    createMutation.mutate(values);
  };

  return (
    <div className="relative min-h-[calc(100vh-4rem)] p-4 md:p-8 overflow-hidden">
      {/* Background decoration */}
      <div className="fixed inset-0 -z-10 pointer-events-none">
        <div className="absolute top-1/4 left-1/4 w-[500px] h-[500px] bg-primary/5 rounded-full blur-[120px]" />
        <div className="absolute bottom-1/4 right-1/4 w-[400px] h-[400px] bg-blue-500/5 rounded-full blur-[100px]" />
      </div>

      <motion.div
        initial={{ opacity: 0, y: 20 }}
        animate={{ opacity: 1, y: 0 }}
        className="@container max-w-7xl mx-auto space-y-8"
      >
        {/* Header */}
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1">
            <Button
              variant="ghost"
              size="sm"
              className="-ml-2 h-8 gap-1 text-muted-foreground hover:text-foreground"
              onClick={() => navigate({ to: '/pipeline/jobs' })}
            >
              <ChevronLeft className="h-4 w-4" />
              <Trans>Back to Jobs</Trans>
            </Button>
            <div className="flex items-center gap-3">
              <div className="p-2 rounded-xl bg-primary/10 text-primary">
                <Rocket className="h-6 w-6" />
              </div>
              <h1 className="text-2xl font-bold tracking-tight">
                <Trans>Create New Pipeline Job</Trans>
              </h1>
            </div>
            <p className="text-muted-foreground">
              <Trans>Configure and launch a manual processing pipeline.</Trans>
            </p>
          </div>

          <div className="flex items-center gap-3">
            <Button
              variant="outline"
              onClick={() => navigate({ to: '/pipeline/jobs' })}
              disabled={createMutation.isPending}
            >
              <Trans>Cancel</Trans>
            </Button>
            <Button
              onClick={form.handleSubmit(onSubmit)}
              disabled={createMutation.isPending}
              className="gap-2 shadow-lg shadow-primary/20"
            >
              {createMutation.isPending ? (
                <>
                  <Loader2 className="h-4 w-4 animate-spin" />
                  <Trans>Creating...</Trans>
                </>
              ) : (
                <>
                  <Rocket className="h-4 w-4" />
                  <Trans>Launch Pipeline</Trans>
                </>
              )}
            </Button>
          </div>
        </div>

        <Form {...form}>
          <form className="grid grid-cols-1 @3xl:grid-cols-12 gap-8">
            {/* Left Column: Configuration */}
            <div className="@3xl:col-span-4 min-w-0 space-y-6">
              <Card className="p-6 relative overflow-hidden">
                <div className="relative z-10 space-y-6">
                  <div className="flex items-center gap-2 mb-2 text-primary">
                    <Info className="h-4 w-4" />
                    <h2 className="text-sm font-semibold uppercase tracking-wider">
                      <Trans>Job Configuration</Trans>
                    </h2>
                  </div>

                  <FormField
                    control={form.control}
                    name="name"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel className="flex items-center gap-2">
                          <FileText className="h-3.5 w-3.5 text-muted-foreground" />
                          <Trans>Pipeline Name</Trans>
                        </FormLabel>
                        <FormControl>
                          <Input
                            placeholder={i18n._(msg`My Archiving Workflow`)}
                            {...field}
                            className="bg-background/50 border-border/60 focus:ring-primary/20"
                          />
                        </FormControl>
                        <FormMessage />
                      </FormItem>
                    )}
                  />

                  <FormField
                    control={form.control}
                    name="streamer_id"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel className="flex items-center gap-2">
                          <User className="h-3.5 w-3.5 text-muted-foreground" />
                          <Trans>Streamer</Trans>
                        </FormLabel>
                        <Select
                          onValueChange={field.onChange}
                          value={field.value ?? ''}
                        >
                          <FormControl>
                            <SelectTrigger className="bg-background/50 border-border/60">
                              <SelectValue
                                placeholder={i18n._(msg`Select a streamer`)}
                              />
                            </SelectTrigger>
                          </FormControl>
                          <SelectContent className="backdrop-blur-xl bg-background/90">
                            {streamers?.map((streamer) => (
                              <SelectItem key={streamer.id} value={streamer.id}>
                                {streamer.name}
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
                    name="session_id"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel className="flex items-center gap-2">
                          <FileText className="h-3.5 w-3.5 text-muted-foreground" />
                          <Trans>Session</Trans>
                        </FormLabel>
                        <Select
                          onValueChange={field.onChange}
                          value={field.value ?? ''}
                        >
                          <FormControl>
                            <SelectTrigger className="bg-background/50 border-border/60">
                              <SelectValue
                                placeholder={i18n._(msg`Select a session`)}
                              />
                            </SelectTrigger>
                          </FormControl>
                          <SelectContent className="backdrop-blur-xl bg-background/90">
                            {sessionsData?.items.map((session) => (
                              <SelectItem key={session.id} value={session.id}>
                                {session.title || session.id.slice(0, 8)}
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
                    name="input_paths"
                    render={({ field }) => (
                      <FormItem>
                        <FormLabel className="flex items-center gap-2">
                          <Video className="h-3.5 w-3.5 text-muted-foreground" />
                          <Trans>Input Paths (one per line)</Trans>
                        </FormLabel>
                        <FormControl>
                          <Textarea
                            rows={4}
                            placeholder={INPUT_PATHS_PLACEHOLDER}
                            {...field}
                            className="font-mono text-xs bg-background/50 border-border/60"
                          />
                        </FormControl>
                        <p className="text-[0.8rem] text-muted-foreground mt-1">
                          <Plural
                            value={parseInputPaths(field.value).length}
                            one="# file"
                            other="# files"
                          />
                        </p>
                        <FormMessage />
                      </FormItem>
                    )}
                  />
                </div>
              </Card>
            </div>

            {/* Right Column: Workflow Editor */}
            <div className="@3xl:col-span-8 min-w-0">
              <Card className="p-6 relative overflow-hidden h-full">
                <div className="relative z-10 flex flex-col h-full">
                  <PipelineWorkflowEditor
                    steps={form.watch('steps') as DagStepDefinition[]}
                    onChange={(steps) =>
                      form.setValue('steps', steps, {
                        shouldDirty: true,
                        shouldValidate: true,
                      })
                    }
                  />
                  {form.formState.errors.steps && (
                    <p className="text-sm font-medium text-destructive mt-2">
                      {form.formState.errors.steps.message}
                    </p>
                  )}
                </div>
              </Card>
            </div>
          </form>
        </Form>
      </motion.div>
    </div>
  );
}
