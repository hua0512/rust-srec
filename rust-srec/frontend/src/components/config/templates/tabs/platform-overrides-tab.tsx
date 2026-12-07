import { useWatch } from 'react-hook-form';
import type { UseFormReturn } from 'react-hook-form';
import { useQuery } from '@tanstack/react-query';
import { platformConfigsQueryOptions } from '@/api/platform-configs';
import { Button } from '@/components/ui/button';
import { Plus, LayoutGrid } from 'lucide-react';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from '@/components/ui/command';
import { useEffect, useRef, useState } from 'react';
import { Trans } from '@lingui/react/macro';
import type { Stage } from '@/api/schemas';

import { formatPlatformName } from '@/lib/platform';
import { platformOptionsFormValue } from '../../platforms/platform-options-value';
import { PlatformOverrideCard } from './platform-override-card';
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CardDescription,
} from '@/components/ui/card';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { TemplateFormValues } from '../template-editor';

interface PlatformOverridesTabProps {
  form: UseFormReturn<TemplateFormValues>;
  templateId?: string;
  /** Platform override to expand on initial entry, as a link asked for. */
  initialPlatform?: string;
  /** Post-processing stage to open inside `initialPlatform`. */
  initialPlatformStage?: Stage;
  /** Called once the linked platform has been shown, so re-entering the tab does not re-apply it. */
  onInitialPlatformShown?: () => void;
}

export function PlatformOverridesTab({
  form,
  templateId,
  initialPlatform,
  initialPlatformStage,
  onInitialPlatformShown,
}: PlatformOverridesTabProps) {
  const { i18n } = useLingui();
  const [open, setOpen] = useState(false);
  const shownRef = useRef(onInitialPlatformShown);
  shownRef.current = onInitialPlatformShown;
  const linkedPlatformRef = useRef(initialPlatform);
  useEffect(() => {
    if (!linkedPlatformRef.current) return;
    shownRef.current?.();
  }, []);

  const { data: platforms = [] } = useQuery(platformConfigsQueryOptions);

  // A field-level subscription: adding or removing an override re-renders this tab, not the
  // component that owns `useForm`.
  const currentOverrides =
    useWatch({ control: form.control, name: 'platform_overrides' }) || {};

  const handleAddOverride = (platformName: string) => {
    // platformName matches the name in the map
    const newOverrides = {
      ...currentOverrides,
      [platformName]: {
        credential_selection: undefined,
        platform_specific_config: platformOptionsFormValue(
          platformName,
          undefined,
        ),
      },
    };
    form.setValue('platform_overrides', newOverrides, { shouldDirty: true });
    setOpen(false);
  };

  const handleRemoveOverride = (platformName: string) => {
    const newOverrides = { ...currentOverrides };
    delete newOverrides[platformName];
    form.setValue('platform_overrides', newOverrides, { shouldDirty: true });
  };

  // Overrides are keyed by platform name; the accounts their selection draws
  // from and danmu-support check need a unique matching platform config.
  const platformFor = (platformName: string) => {
    const matches = platforms.filter(
      (platform) => platform.name === platformName,
    );
    return matches.length === 1 ? matches[0] : undefined;
  };

  // Filter out already overridden platforms
  const availablePlatforms = platforms.filter(
    (p) => !Object.keys(currentOverrides).includes(p.name),
  );

  return (
    <Card>
      <CardHeader className="pb-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-3">
            <div className="p-2 rounded-lg bg-teal-500/10 text-teal-600 dark:text-teal-400">
              <LayoutGrid className="w-5 h-5" />
            </div>
            <div className="space-y-1">
              <CardTitle className="text-lg">
                <Trans>Platform Overrides</Trans>
              </CardTitle>
              <CardDescription>
                <Trans>
                  Override pipelines and platform options for specific
                  platforms.
                </Trans>
              </CardDescription>
            </div>
          </div>

          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
              <Button variant="outline" size="sm" className="gap-2">
                <Plus className="w-4 h-4" />
                <Trans>Add Override</Trans>
              </Button>
            </PopoverTrigger>
            <PopoverContent className="w-[200px] p-0" align="end">
              <Command>
                <CommandInput placeholder={i18n._(msg`Search platform...`)} />
                <CommandList>
                  <CommandEmpty>
                    <Trans>No platform found.</Trans>
                  </CommandEmpty>
                  <CommandGroup>
                    {availablePlatforms.map((platform) => (
                      <CommandItem
                        key={platform.id}
                        value={platform.name}
                        keywords={[formatPlatformName(platform.name)]}
                        onSelect={() => handleAddOverride(platform.name)}
                      >
                        {formatPlatformName(platform.name)}
                      </CommandItem>
                    ))}
                  </CommandGroup>
                </CommandList>
              </Command>
            </PopoverContent>
          </Popover>
        </div>
      </CardHeader>
      <CardContent className="space-y-4">
        {Object.keys(currentOverrides).length === 0 && (
          <div className="flex flex-col items-center justify-center p-8 border-2 border-dashed rounded-lg text-muted-foreground bg-muted/10">
            <LayoutGrid className="w-10 h-10 mb-3 opacity-20" />
            <p className="text-sm font-medium">
              <Trans>No platform overrides configured</Trans>
            </p>
            <p className="text-xs mt-1 max-w-xs text-center">
              <Trans>
                Add an override to customize behavior for specific platforms.
              </Trans>
            </p>
          </div>
        )}
        {Object.keys(currentOverrides).map((platformName) => {
          const matched = platformFor(platformName);
          const isLinked = platformName === initialPlatform;
          return (
            <PlatformOverrideCard
              key={platformName}
              platformName={platformName}
              platform={
                matched ? { id: matched.id, name: matched.name } : undefined
              }
              danmuUnsupported={matched?.danmu_supported === false}
              defaultOpen={isLinked}
              initialStage={isLinked ? initialPlatformStage : undefined}
              templateId={templateId}
              form={form}
              onRemove={() => handleRemoveOverride(platformName)}
            />
          );
        })}
      </CardContent>
    </Card>
  );
}
