import type { Stage } from '@/api/schemas';
import { ReactNode, useMemo, useState } from 'react';
import { motion } from 'motion/react';
import { Trans } from '@lingui/react/macro';
import { useQuery } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import { Activity, ArrowLeft, Settings } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Form } from '@/components/ui/form';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { cn } from '@/lib/utils';
import { containerVariants, itemVariants } from '@/lib/animation';
import { platformConfigQueryOptions } from '@/api/platform-configs';
import { templatesQueryOptions } from '@/api/templates';
import {
  CredentialSelectionSchema,
  selectionUsage,
} from '@/api/schemas/credential-profiles';
import {
  toStreamerFormValues,
  useStreamerForm,
  type StreamerPayload,
} from '@/hooks/use-streamer-form';
import { startSave } from '@/hooks/use-form-record-sync';
import { useStreamerNameAutofill } from '@/hooks/use-streamer-name-autofill';
import type { getStreamer } from '@/server/functions';

import { AddStreamerStep } from './add-streamer-step';
import { StreamerGeneralSettings } from './config/streamer-general-settings';
import { StreamerConfiguration } from './config/streamer-configuration';
import { StreamerTabs, StreamerTab } from './config/streamer-tabs';
import { SaveFab } from '@/components/shared/save-fab';
import { BigoPollingNotice } from '@/components/shared/bigo-notifications';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { enginesQueryOptions } from '@/api/engines';

type Streamer = NonNullable<Awaited<ReturnType<typeof getStreamer>>>;

interface StreamerEditorProps {
  mode: 'create' | 'edit';
  /** Required in edit mode; seeds and re-seeds the form. */
  streamer?: Streamer;
  /** `onSaved` takes the streamer as stored, so what was submitted no longer counts as edited. */
  onSubmit: (
    payload: StreamerPayload,
    onSaved: (saved: Streamer) => void,
  ) => void;
  isSubmitting: boolean;
  /** Appended after General and Advanced, e.g. the Filters tab. */
  extraTabs?: StreamerTab[];
  /** Opens Advanced on its post-processing tab at this stage, as a link asked for. */
  pipelineStage?: Stage;
}

/**
 * The streamer form, in both the modes it is used.
 *
 * `create` starts with a step that needs only a link and offers the rest of the form as a second
 * one; `edit` is the settings tab of the streamer's page. Both drive one [`useStreamerForm`]
 * instance, so validation, autofill and the submit payload cannot diverge.
 */
export function StreamerEditor({
  mode,
  streamer,
  onSubmit,
  isSubmitting,
  extraTabs = [],
  pipelineStage,
}: StreamerEditorProps) {
  const [stage, setStage] = useState<1 | 2>(1);

  const {
    form,
    isAutofilling,
    handleAutofillName,
    trimAndValidateUrl,
    toPayload,
    onInvalid,
  } = useStreamerForm({ streamer });
  const { isFilling, fillFrom } = useStreamerNameAutofill(form, {
    enabled: mode === 'create' && stage === 1,
  });

  const { data: templates = [] } = useQuery(templatesQueryOptions);
  const { data: engines } = useQuery(enginesQueryOptions);

  // Accounts are selected from the saved streamer's platform, the one its
  // stored selection belongs to, even while an edited URL points elsewhere.
  const platformConfigId = streamer?.platform_config_id;
  const { data: platformConfig } = useQuery({
    ...platformConfigQueryOptions(platformConfigId ?? ''),
    enabled: Boolean(platformConfigId),
  });
  const templateId = useWatch({ control: form.control, name: 'template_id' });
  const selectedTemplate = templates.find(
    (template) => template.id === templateId,
  );
  const credentialPlatform = useMemo(() => {
    if (!platformConfig) return undefined;
    const { id, name } = platformConfig;
    // The form can change templates before saving. Only the exact platform
    // entry participates, even when it inherits the account itself.
    const override = CredentialSelectionSchema.safeParse(
      selectedTemplate?.platform_overrides?.[name]?.credential_selection,
    );
    const inheritedUsage =
      templateId && templateId !== 'none' && !selectedTemplate
        ? null
        : (selectionUsage(override.data) ??
          selectionUsage(platformConfig.credential_selection));
    return { id, name, inheritedUsage };
  }, [platformConfig, selectedTemplate, templateId]);

  const isDirty = form.formState.isDirty;
  const url = useWatch({ control: form.control, name: 'url' });

  // Guard against losing edits to an accidental navigation. It is off while a save is pending; a
  // caller that leaves after the save settles must bypass it (`ignoreBlocker`).
  const unsavedChangesGuard = (
    <UnsavedChangesGuard when={isDirty && !isSubmitting} />
  );

  const submit = form.handleSubmit((data) => {
    const onSaved = startSave(form);
    onSubmit(toPayload(data), (saved) => onSaved(toStreamerFormValues(saved)));
  }, onInvalid);

  const tabs: StreamerTab[] = [
    {
      value: 'general',
      label: <Trans>General</Trans>,
      icon: <Settings className="h-4 w-4" />,
      content: (
        <TabCard
          title={<Trans>General Configuration</Trans>}
          description={<Trans>Basic settings for the streamer.</Trans>}
        >
          <div className="mb-6 empty:hidden">
            <BigoPollingNotice url={url} streamerId={streamer?.id} />
          </div>
          <StreamerGeneralSettings
            form={form}
            templates={templates}
            onAutofillName={handleAutofillName}
            isAutofilling={isAutofilling}
            // Collected in the first step.
            hideIdentityFields={mode === 'create'}
          />
        </TabCard>
      ),
    },
    {
      value: 'advanced',
      label: <Trans>Advanced</Trans>,
      icon: <Activity className="h-4 w-4" />,
      content: (
        <TabCard
          title={<Trans>Advanced Configuration</Trans>}
          description={
            <Trans>Override global defaults for this streamer.</Trans>
          }
        >
          <StreamerConfiguration
            form={form}
            engines={engines}
            streamerId={streamer?.id}
            platformConfigId={platformConfigId}
            credentialPlatform={credentialPlatform}
            pipelineStage={pipelineStage}
          />
        </TabCard>
      ),
    },
    ...extraTabs,
  ];

  if (mode === 'create' && stage === 1) {
    return (
      <Form {...form}>
        {unsavedChangesGuard}
        <AddStreamerStep
          form={form}
          trimAndValidateUrl={trimAndValidateUrl}
          fillNameFrom={fillFrom}
          onAutofillName={handleAutofillName}
          isAutofilling={isAutofilling || isFilling}
          onAdd={() => void submit()}
          onMoreSettings={() => setStage(2)}
          isSubmitting={isSubmitting}
        />
      </Form>
    );
  }

  return (
    <Form {...form}>
      {unsavedChangesGuard}
      <motion.div
        variants={containerVariants}
        initial="hidden"
        animate="visible"
        // Leaves room to scroll the end of the form clear of the save button.
        className={cn(
          'space-y-8 pb-32',
          mode === 'create' && 'mx-auto max-w-5xl p-4 pb-32 md:p-8 md:pb-32',
        )}
      >
        {mode === 'create' && (
          <motion.div variants={itemVariants}>
            <Button type="button" variant="ghost" onClick={() => setStage(1)}>
              <ArrowLeft className="mr-2 h-4 w-4" />
              <Trans>Back to link</Trans>
            </Button>
          </motion.div>
        )}

        <form id="streamer-form" onSubmit={submit}>
          <motion.div variants={itemVariants}>
            <StreamerTabs
              tabs={tabs}
              // A link to a pipeline stage opens the tab holding post-processing.
              defaultValue={pipelineStage ? 'advanced' : undefined}
            />
          </motion.div>
        </form>

        <SaveFab
          isSaving={isSubmitting}
          formId="streamer-form"
          // Nothing is dirty yet on a fresh create, but the action still has to be reachable.
          alwaysVisible={mode === 'create'}
          label={
            mode === 'create' ? (
              <Trans>Add streamer</Trans>
            ) : (
              <Trans>Save changes</Trans>
            )
          }
        />
      </motion.div>
    </Form>
  );
}

/**
 * Panel shell for the editor's tabs, so General and Advanced share one surface treatment rather
 * than each declaring its own header markup.
 *
 * The Filters tab is not wrapped in this: `StreamerFiltersTab` carries its own header row with
 * the "add filter" action in it.
 */
function TabCard({
  title,
  description,
  children,
}: {
  title: ReactNode;
  description: ReactNode;
  children: ReactNode;
}) {
  return (
    <Card>
      {/* Phones keep the padding of the cards nested inside small. */}
      <CardHeader className="px-4 sm:px-6">
        <CardTitle>{title}</CardTitle>
        <CardDescription>{description}</CardDescription>
      </CardHeader>
      <CardContent className="px-4 sm:px-6">{children}</CardContent>
    </Card>
  );
}
