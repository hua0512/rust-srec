import { useId, useMemo } from 'react';
import {
  useFormContext,
  useWatch,
  type Control,
  type FieldPath,
  type FieldValues,
} from 'react-hook-form';
import { z } from 'zod';
import { useLingui } from '@lingui/react';
import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { FolderSearch, Plus, Terminal, Trash2 } from 'lucide-react';
import type { FileKind } from '@/api/schemas';
import { FilterPill } from '@/components/shared/filter-pill';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import { Textarea } from '@/components/ui/textarea';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { ProcessorFormRoot } from './processor-form-context';
import {
  PROCESSOR_SELECT_TRIGGER,
  ProcessorDisclosure,
  ProcessorFieldLabel,
  ProcessorFilterField,
  ProcessorSection,
  ProcessorTextField,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { ExecuteConfigSchema } from '../processor-schemas';

type ExecuteConfig = z.infer<typeof ExecuteConfigSchema>;

const SCAN_FIELDS: ReadonlyArray<keyof ExecuteConfig> = [
  'scan_output_dir',
  'scan_extension',
];

const PATH_PLACEHOLDERS = [
  { token: '{input}', hint: msg`First input file path` },
  { token: '{output}', hint: msg`First output file path` },
  { token: '{inputs_json}', hint: msg`JSON array of all inputs` },
  { token: '{outputs_json}', hint: msg`JSON array of all outputs` },
  {
    token: '{manifest_json}',
    hint: msg`JSON of the recording's pairing (video and chat per segment), or null`,
  },
  { token: '{inputN}', hint: msg`Nth input: {input0}, {input1}...` },
  { token: '{outputN}', hint: msg`Nth output: {output0}, {output1}...` },
] as const;

const METADATA_PLACEHOLDERS = [
  { token: '{streamer_id}', hint: msg`Streamer ID` },
  { token: '{session_id}', hint: msg`Recording ID` },
  { token: '{streamer}', hint: msg`Sanitized streamer name` },
  { token: '{title}', hint: msg`Sanitized recording title` },
  { token: '{platform}', hint: msg`Platform name` },
] as const;

const TIME_PLACEHOLDERS = [
  { token: '%Y', hint: msg`Year (4 digits)` },
  { token: '%m', hint: msg`Month (01-12)` },
  { token: '%d', hint: msg`Day (01-31)` },
  { token: '%H', hint: msg`Hour (00-23)` },
  { token: '%M', hint: msg`Minute (00-59)` },
  { token: '%S', hint: msg`Second (00-59)` },
  { token: '%t', hint: msg`Unix timestamp` },
] as const;

const KIND_CHOICES: ReadonlyArray<{
  kind: FileKind;
  label: MessageDescriptor;
}> = [
  { kind: 'video', label: msg`Videos` },
  { kind: 'audio', label: msg`Audio` },
  { kind: 'chat', label: msg`Chat` },
  { kind: 'subtitle', label: msg`Subtitles` },
  { kind: 'image', label: msg`Images` },
  { kind: 'archive', label: msg`Archives` },
  { kind: 'other', label: msg`Other files` },
];

/** The kinds of file the command is for. None chosen means every file. */
function InputKindsField({
  control,
  name,
}: {
  control: Control<FieldValues>;
  name: FieldPath<FieldValues>;
}) {
  const { i18n } = useLingui();
  const labelId = useId();
  const chosen = (useWatch({ control, name }) ?? []) as FileKind[];

  return (
    <ProcessorFilterField fieldKeys={['input_kinds']}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={
                <span id={labelId}>
                  <Trans>Files to run on</Trans>
                </span>
              }
              fieldKey="input_kinds"
              plain
            />
            <div
              role="group"
              aria-labelledby={labelId}
              className="flex w-fit flex-wrap gap-0.5 rounded-2xl border border-border/50 bg-muted/30 p-1"
            >
              <FilterPill
                isActive={chosen.length === 0}
                onClick={() => field.onChange(null)}
              >
                <Trans>All files</Trans>
              </FilterPill>
              {KIND_CHOICES.map(({ kind, label }) => {
                const isActive = chosen.includes(kind);
                return (
                  <FilterPill
                    key={kind}
                    isActive={isActive}
                    onClick={() => {
                      const next = isActive
                        ? chosen.filter((other) => other !== kind)
                        : [...chosen, kind];
                      field.onChange(next.length > 0 ? next : null);
                    }}
                  >
                    {i18n._(label)}
                  </FilterPill>
                );
              })}
            </div>
            <FormDescription className="text-xs leading-relaxed">
              <Trans>
                If you choose some kinds, the command receives only those files
                and the others go straight to the next step. It does not run
                when none of them arrive.
              </Trans>
            </FormDescription>
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

export function ExecuteConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<ExecuteConfig>(pathPrefix);
  const { unregister, setValue, getValues, clearErrors } = useFormContext();
  const modeId = useId();
  const [program, scanOutputDir, scanExtension] = useWatch({
    control,
    name: [
      fieldPath('program'),
      fieldPath('scan_output_dir'),
      fieldPath('scan_extension'),
    ],
  }) as [
    string | null | undefined,
    string | null | undefined,
    string | null | undefined,
  ];
  const mode = program == null ? 'command' : 'program';

  const changeMode = (nextMode: string) => {
    // Radix can emit an empty value while a surrounding form is reset.
    if ((nextMode !== 'command' && nextMode !== 'program') || nextMode === mode)
      return;
    // Unregister also removes defaults, so a hidden mode cannot reappear on save.
    unregister([fieldPath('command'), fieldPath('program'), fieldPath('args')]);
    setValue(fieldPath(nextMode), '', { shouldDirty: true });
    if (nextMode === 'program') {
      setValue(fieldPath('args'), [], { shouldDirty: true });
    }
  };

  const scanSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (scanOutputDir?.trim()) {
      chips.push({ label: scanOutputDir.trim(), modified: true });
    }
    if (scanExtension?.trim()) {
      chips.push({ label: `.${scanExtension.trim()}`, modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Optional`) });
    }
    return chips;
  }, [i18n, scanOutputDir, scanExtension]);

  return (
    <ProcessorFormRoot
      schema={ExecuteConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorSection
        icon={Terminal}
        iconClassName="text-emerald-500"
        title={<Trans>Execution</Trans>}
      >
        <div className="space-y-4">
          <div className="space-y-1.5">
            <Label htmlFor={modeId} className="text-xs font-medium">
              <Trans>Execution mode</Trans>
            </Label>
            <Select value={mode} onValueChange={changeMode}>
              <SelectTrigger id={modeId} className={PROCESSOR_SELECT_TRIGGER}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="command">
                  <Trans>Shell command</Trans>
                </SelectItem>
                <SelectItem value="program">
                  <Trans>Program and arguments</Trans>
                </SelectItem>
              </SelectContent>
            </Select>
            <p className="text-[11px] text-muted-foreground">
              <Trans>
                Switching modes clears the previous command or program and
                arguments.
              </Trans>
            </p>
          </div>

          <InputKindsField control={control} name={fieldPath('input_kinds')} />

          {mode === 'program' ? (
            <>
              <ProcessorTextField
                control={control}
                name={fieldPath('program')}
                label={<Trans>Program</Trans>}
                description={
                  <Trans>
                    Fixed executable name or path on the server. Placeholders
                    are expanded only in arguments. On Windows servers, use
                    shell command mode for .bat or .cmd files.
                  </Trans>
                }
                placeholder="ffmpeg"
                className="font-mono text-xs"
              />
              <FormField
                control={control}
                name={fieldPath('args')}
                render={({ field }) => {
                  const args: unknown[] = Array.isArray(field.value)
                    ? field.value
                    : [];
                  const updateArgs = (
                    update: (current: unknown[]) => unknown[],
                  ) => {
                    // Child Controllers update individual entries without
                    // rerendering this array Controller. Read the latest argv
                    // before adding/removing so recent edits are retained.
                    const current = getValues(fieldPath('args'));
                    clearErrors(fieldPath('args'));
                    field.onChange(
                      update(Array.isArray(current) ? current : []),
                    );
                  };
                  return (
                    <FormItem className="gap-2">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-xs font-medium">
                          <Trans>Arguments</Trans>
                        </span>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          className="h-8 gap-1.5 text-xs"
                          onClick={() =>
                            updateArgs((current) => [...current, ''])
                          }
                        >
                          <Plus className="size-3.5" />
                          <Trans>Add argument</Trans>
                        </Button>
                      </div>
                      <FormDescription className="text-xs">
                        <Trans>
                          Each box is one argument, in order. Empty arguments,
                          spaces, quotes and line breaks are preserved. Do not
                          add shell quotes. Placeholders below are expanded
                          without shell interpretation.
                        </Trans>
                      </FormDescription>
                      {args.map((_, index) => {
                        const number = index + 1;
                        return (
                          <FormField
                            key={index}
                            control={control}
                            name={fieldPath(`args.${index}`)}
                            render={({ field: argument }) => (
                              <FormItem className="gap-1.5">
                                <div className="flex items-center justify-between gap-2">
                                  <FormLabel className="text-xs font-medium">
                                    <Trans>Argument {number}</Trans>
                                  </FormLabel>
                                  <Button
                                    type="button"
                                    variant="ghost"
                                    size="icon"
                                    className="size-7 text-muted-foreground hover:text-destructive"
                                    aria-label={i18n._(
                                      msg`Remove argument ${number}`,
                                    )}
                                    onClick={() =>
                                      updateArgs((current) =>
                                        current.filter(
                                          (_, itemIndex) => itemIndex !== index,
                                        ),
                                      )
                                    }
                                  >
                                    <Trash2 className="size-3.5" />
                                  </Button>
                                </div>
                                <FormControl>
                                  <Textarea
                                    rows={2}
                                    className="font-mono text-xs"
                                    {...argument}
                                    value={argument.value ?? ''}
                                  />
                                </FormControl>
                                <FormMessage />
                              </FormItem>
                            )}
                          />
                        );
                      })}
                      <FormMessage />
                    </FormItem>
                  );
                }}
              />
            </>
          ) : (
            <FormField
              control={control}
              name={fieldPath('command')}
              render={({ field }) => (
                <FormItem className="gap-1.5">
                  <ProcessorFieldLabel label={<Trans>Command</Trans>} />
                  <FormControl>
                    <Textarea
                      placeholder="ffmpeg -nostdin -n -i {input} -c copy {output}"
                      className="rounded-lg border-border/60 bg-background/80 font-mono text-xs focus-visible:bg-background"
                      rows={4}
                      {...field}
                      value={field.value ?? ''}
                    />
                  </FormControl>
                  <FormDescription className="text-xs leading-relaxed">
                    <Trans>
                      Runs in the server's shell. With placeholders, use a fixed
                      command name and ordinary arguments or file redirects.
                      Shell expansions, command groups and nested shells are
                      unsupported. Windows servers also reject pipes, multiline
                      templates, batch scripts and builtins with placeholders,
                      such as echo.
                    </Trans>
                  </FormDescription>
                  <FormMessage />
                </FormItem>
              )}
            />
          )}

          {/* Keep the block legend outside FormDescription's paragraph for SSR. */}
          <div className="rounded-lg border border-border/50 bg-muted/20 p-3 text-muted-foreground">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
              <div className="space-y-1.5">
                <div className="text-[10px] font-semibold uppercase tracking-wider opacity-75">
                  <Trans>Path Variables</Trans>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {PATH_PLACEHOLDERS.map((item) => (
                    <Badge
                      key={item.token}
                      variant="outline"
                      className="cursor-help border-border/60 bg-background/70 font-mono text-[10px]"
                      title={i18n._(item.hint)}
                    >
                      {item.token}
                    </Badge>
                  ))}
                </div>
              </div>

              <div className="space-y-1.5">
                <div className="text-[10px] font-semibold uppercase tracking-wider opacity-75">
                  <Trans>Metadata Variables</Trans>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {METADATA_PLACEHOLDERS.map((item) => (
                    <Badge
                      key={item.token}
                      variant="outline"
                      className="cursor-help border-border/60 bg-background/70 font-mono text-[10px]"
                      title={i18n._(item.hint)}
                    >
                      {item.token}
                    </Badge>
                  ))}
                </div>
              </div>

              <div className="col-span-full space-y-1.5 border-t border-border/30 pt-2.5">
                <div className="text-[10px] font-semibold uppercase tracking-wider opacity-75">
                  <Trans>Time Placeholders (Local Time)</Trans>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {TIME_PLACEHOLDERS.map((item) => (
                    <Badge
                      key={item.token}
                      variant="outline"
                      className="cursor-help border-dashed bg-muted/30 font-mono text-[10px]"
                      title={i18n._(item.hint)}
                    >
                      {item.token}
                    </Badge>
                  ))}
                </div>
              </div>
            </div>
          </div>
        </div>
      </ProcessorSection>

      <ProcessorDisclosure<ExecuteConfig>
        id="execute-output-scan"
        icon={FolderSearch}
        iconClassName="text-blue-500"
        title={<Trans>Output Detection</Trans>}
        summary={scanSummary}
        fields={SCAN_FIELDS}
        control={control}
        fieldPath={fieldPath}
      >
        <p className="text-xs text-muted-foreground">
          <Trans>
            Scan a directory for new files created by the command. Detected
            files will be passed to the next step.
          </Trans>
        </p>
        <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4">
          <ProcessorTextField
            control={control}
            name={fieldPath('scan_output_dir')}
            label={<Trans>Scan Directory</Trans>}
            description={
              <Trans>
                Directory to scan for new files after command execution
              </Trans>
            }
            placeholder={i18n._(msg`e.g. /output/processed/`)}
            className="font-mono text-xs"
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('scan_extension')}
            label={<Trans>File Extension Filter</Trans>}
            description={
              <Trans>
                Only include files with this extension (without dot)
              </Trans>
            }
            placeholder={i18n._(msg`e.g. mp4`)}
            className="font-mono text-xs"
          />
        </div>
      </ProcessorDisclosure>
    </ProcessorFormRoot>
  );
}
