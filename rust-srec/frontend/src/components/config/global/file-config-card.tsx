import { memo } from 'react';
import { useWatch } from 'react-hook-form';
import { SettingsCard } from '../settings-card';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { FolderOutput } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';
import { DesktopPathInput } from '@/components/config/shared/desktop-path-input';
import { cn } from '@/lib/utils';
import {
  FORMAT_PRESETS,
  TEMPLATE_TOKENS,
  buildOutputPathPreview,
} from './output-path-preview';

function OutputPreviewFooter() {
  const [outputFolder, filenameTemplate, format, recordDanmu, autoThumbnail] =
    useWatch({
      name: [
        'output_folder',
        'output_filename_template',
        'output_file_format',
        'record_danmu',
        'auto_thumbnail',
      ],
    }) as [
      string | undefined,
      string | undefined,
      string | undefined,
      boolean | undefined,
      boolean | undefined,
    ];

  const previewPath = buildOutputPathPreview({
    outputFolder,
    filenameTemplate,
    format,
  });

  return (
    <div className="px-5 py-3 sm:px-6 bg-muted/20 flex flex-wrap items-center justify-between gap-2.5">
      <div className="flex min-w-0 flex-1 items-center gap-2.5">
        <span className="text-[11px] font-medium text-muted-foreground shrink-0">
          <Trans>Example output</Trans>
        </span>
        <code
          title={previewPath}
          className="min-w-0 flex-1 truncate font-mono text-xs text-foreground"
        >
          {previewPath}
        </code>
      </div>
      {(recordDanmu || autoThumbnail) && (
        <div className="flex items-center gap-1.5 shrink-0">
          {recordDanmu && (
            <span className="inline-flex items-center rounded-md border border-border/60 bg-background/80 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground">
              .xml
            </span>
          )}
          {autoThumbnail && (
            <span className="inline-flex items-center rounded-md border border-border/60 bg-background/80 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground">
              .jpg
            </span>
          )}
        </div>
      )}
    </div>
  );
}

export const FileConfigCard = memo(() => {
  return (
    <SettingsCard
      title={<Trans>File Configuration</Trans>}
      description={<Trans>Output paths, templates, and formats.</Trans>}
      icon={FolderOutput}
      iconColor="text-blue-500"
      iconBgColor="bg-blue-500/10"
      footer={<OutputPreviewFooter />}
    >
      <div className="space-y-5">
        <div className="grid grid-cols-1 @lg:grid-cols-2 gap-3">
          <FlagFormField
            fieldName="record_danmu"
            title={<Trans>Record Danmu</Trans>}
            description={
              <Trans>
                Enable recording of danmu/chat messages along with the video.
              </Trans>
            }
          />

          <FlagFormField
            fieldName="auto_thumbnail"
            title={<Trans>Auto Thumbnail</Trans>}
            description={
              <Trans>
                Automatically generate a thumbnail for the first segment of each
                session.
              </Trans>
            }
          />
        </div>

        <div className="border-t border-border/50 pt-5 space-y-5">
          <FormField
            name="output_folder"
            render={({ field }) => (
              <FormItem className="space-y-2">
                <ConfigFieldLabel>
                  <Trans>Output Folder</Trans>
                </ConfigFieldLabel>
                <FormControl>
                  <DesktopPathInput
                    className={cn(CONFIG_INPUT, 'font-mono text-[13px]')}
                    placeholder="/path/to/downloads"
                    pickerMode="directory"
                    showOpenFolder
                    onPickValue={(val) => field.onChange(val)}
                    {...field}
                  />
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />

          <div className="grid grid-cols-1 @lg:grid-cols-[minmax(0,1fr)_220px] gap-5">
            <FormField
              name="output_filename_template"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Filename Template</Trans>
                  </ConfigFieldLabel>
                  <FormControl>
                    <Input
                      className={cn(CONFIG_INPUT, 'font-mono text-[13px]')}
                      placeholder="{streamer}-%Y%m%d-%H%M%S-{title}"
                      {...field}
                    />
                  </FormControl>
                  <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                    {TEMPLATE_TOKENS.map((token) => (
                      <button
                        key={token}
                        type="button"
                        onClick={() =>
                          field.onChange(`${field.value ?? ''}${token}`)
                        }
                        className="rounded-md border border-border/60 bg-muted/40 px-2 py-0.5 font-mono text-[11px] text-muted-foreground transition-colors hover:border-primary/40 hover:bg-primary/10 hover:text-primary cursor-pointer outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
                      >
                        {token}
                      </button>
                    ))}
                  </div>
                  <FormDescription className={CONFIG_DESCRIPTION}>
                    <Trans>Click a token to append it to the template.</Trans>
                  </FormDescription>
                  <FormMessage />
                </FormItem>
              )}
            />

            <FormField
              name="output_file_format"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Format</Trans>
                  </ConfigFieldLabel>
                  <FormControl>
                    <Input
                      className={cn(CONFIG_INPUT, 'font-mono text-[13px]')}
                      placeholder="mp4"
                      {...field}
                    />
                  </FormControl>
                  <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                    {FORMAT_PRESETS.map((fmt) => {
                      const active = field.value === fmt;
                      return (
                        <button
                          key={fmt}
                          type="button"
                          aria-pressed={active}
                          onClick={() => field.onChange(fmt)}
                          className={cn(
                            'rounded-md border px-2 py-0.5 font-mono text-[11px] uppercase transition-colors cursor-pointer outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50',
                            active
                              ? 'border-primary/40 bg-primary/10 text-primary font-semibold'
                              : 'border-border/60 bg-muted/40 text-muted-foreground hover:border-border hover:text-foreground',
                          )}
                        >
                          {fmt}
                        </button>
                      );
                    })}
                  </div>
                  <FormMessage />
                </FormItem>
              )}
            />
          </div>
        </div>
      </div>
    </SettingsCard>
  );
});

FileConfigCard.displayName = 'FileConfigCard';
