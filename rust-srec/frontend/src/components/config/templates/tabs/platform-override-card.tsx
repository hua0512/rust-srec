import type { UseFormReturn } from 'react-hook-form';
import { Button } from '@/components/ui/button';
import {
  Trash2,
  ChevronDown,
  ChevronRight,
  LayoutGrid,
  Boxes,
} from 'lucide-react';
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible';
import { useMemo, useState } from 'react';
import { Trans } from '@lingui/react/macro';
import { Card, CardHeader, CardContent } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import { formatPlatformName } from '@/lib/platform';
import { PlatformSpecificTab } from '../../platforms/tabs/platform-specific-tab';
import {
  SharedConfigEditor,
  SharedConfigPaths,
  ExtraTab,
} from '../../shared-config-editor';
import { configPath } from '../../shared/form-path';
import type { TemplateFormValues } from '../template-editor';
import type { Stage } from '@/api/schemas';
import type { PipelineInheritLayer } from '../../shared/use-effective-pipelines';
import { CredentialSettingsField } from '@/components/credentials/credential-settings-field';
import type { CredentialPlatform } from '@/api/schemas/credential-profiles';

interface PlatformOverrideCardProps {
  platformName: string;
  /** The platform `platformName` resolves to, once the platform list has loaded. */
  platform?: CredentialPlatform;
  /** True when the matched platform does not support recording danmu. */
  danmuUnsupported?: boolean;
  /** Opens this card expanded when arriving from a link targeting this platform. */
  defaultOpen?: boolean;
  /** Opens the nested post-processing tab at this stage when arriving from a link. */
  initialStage?: Stage;
  templateId?: string;
  form: UseFormReturn<TemplateFormValues>;
  onRemove: () => void;
}

export function PlatformOverrideCard({
  platformName,
  platform,
  danmuUnsupported,
  defaultOpen,
  initialStage,
  templateId,
  form,
  onRemove,
}: PlatformOverrideCardProps) {
  const [isOpen, setIsOpen] = useState(!!defaultOpen);
  const pipelineInherits = useMemo(
    (): PipelineInheritLayer[] => [
      { kind: 'template_self' },
      { kind: 'platform', id: platform?.id, name: platformName },
      { kind: 'global' },
    ],
    [platform?.id, platformName],
  );

  // Dynamic base path for this override
  const basePath = `platform_overrides.${platformName}`;

  // Only the pipeline paths are rendered (see `availableTabs` below); the rest satisfy the shared
  // editor's type.
  const paths: SharedConfigPaths<TemplateFormValues> = {
    streamSelection: configPath<TemplateFormValues>(
      basePath,
      'stream_selection_config',
    ),
    retryPolicy: configPath<TemplateFormValues>(
      basePath,
      'download_retry_policy',
    ),
    output: basePath,
    limits: basePath,
    danmu: basePath,
    pipeline: configPath<TemplateFormValues>(basePath, 'pipeline'),
    sessionCompletePipeline: configPath<TemplateFormValues>(
      basePath,
      'session_complete_pipeline',
    ),
    pairedSegmentPipeline: configPath<TemplateFormValues>(
      basePath,
      'paired_segment_pipeline',
    ),
  };

  const extraTabs: ExtraTab[] = [
    {
      value: 'accounts',
      label: <Trans>Accounts</Trans>,
      content: (
        <CredentialSettingsField
          form={form}
          name={configPath<TemplateFormValues>(
            basePath,
            'credential_selection',
          )}
          scope={
            templateId
              ? { type: 'template', template_id: templateId }
              : undefined
          }
          platform={platform}
        />
      ),
    },
    {
      value: 'specific',
      label: <Trans>Specific</Trans>,
      icon: Boxes,
      content: (
        <PlatformSpecificTab
          inherited
          form={form}
          basePath={basePath}
          platformName={platformName}
        />
      ),
    },
  ];

  return (
    <Card
      className={cn(
        'border-border/50 transition-all duration-200',
        isOpen
          ? 'shadow-md ring-1 ring-primary/5 border-primary/20'
          : 'shadow-sm hover:shadow-md hover:border-primary/20',
      )}
    >
      <Collapsible open={isOpen} onOpenChange={setIsOpen}>
        <CardHeader className="p-0">
          <div className="flex items-center justify-between p-4">
            <h4 className="flex flex-1 min-w-0">
              <CollapsibleTrigger asChild>
                <button
                  type="button"
                  className="group/trigger flex items-center gap-4 flex-1 cursor-pointer text-left rounded-lg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <span className="flex w-8 h-8 items-center justify-center rounded-md group-hover/trigger:bg-muted/80 shrink-0">
                    {isOpen ? (
                      <ChevronDown className="h-4 w-4" />
                    ) : (
                      <ChevronRight className="h-4 w-4" />
                    )}
                  </span>

                  <span className="flex items-center gap-3">
                    <span className="p-2 bg-teal-500/10 text-teal-600 dark:text-teal-400 rounded-lg">
                      <LayoutGrid className="w-5 h-5" />
                    </span>
                    <span className="flex flex-col">
                      <span className="font-semibold text-base">
                        {formatPlatformName(platformName)}
                      </span>
                      <span className="text-xs text-muted-foreground">
                        <Trans>Platform Override Settings</Trans>
                      </span>
                    </span>
                  </span>
                </button>
              </CollapsibleTrigger>
            </h4>

            <Button
              variant="ghost"
              size="icon"
              className="h-9 w-9 text-muted-foreground hover:text-destructive hover:bg-destructive/10 transition-colors"
              onClick={(e) => {
                e.stopPropagation();
                onRemove();
              }}
            >
              <Trash2 className="h-4 w-4" />
              <span className="sr-only">
                <Trans>Remove platform override</Trans>
              </span>
            </Button>
          </div>
        </CardHeader>

        <CollapsibleContent className="animate-in slide-in-from-top-2 fade-in duration-200">
          <CardContent className="pt-0 pb-6 px-4 sm:px-6 border-t border-border/40 bg-muted/5 mt-4">
            <SharedConfigEditor
              form={form}
              paths={paths}
              extraTabs={extraTabs}
              defaultTab="specific"
              pipelineStage={initialStage}
              danmuUnsupported={danmuUnsupported}
              pipelineInherits={pipelineInherits}
              pipelineScope="template_override"
              // A recording takes only the extractor options, the account selection and the
              // pipelines from a template's per-platform override; anything else stored there
              // never reaches it.
              availableTabs={['pipeline']}
              configMode="object"
            />
          </CardContent>
        </CollapsibleContent>
      </Collapsible>
    </Card>
  );
}
