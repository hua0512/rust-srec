import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import { toast } from 'sonner';
import { z } from 'zod';
import { queryKeys } from '@/api/query-keys';
import { Badge } from '@/components/ui/badge';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Cloud, CloudUpload, Gauge, HardDrive, Settings2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { AliyunPanConfigSchema } from '../processor-schemas';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { FieldHint } from './field-hint';
import { PLACEHOLDER_TOKENS } from '../../constants';
import {
  aliyunPanLogout,
  getAliyunPanStatus,
  switchAliyunPanDrive,
} from '@/server/functions/aliyunpan';
import { AliyunPanLoginDialog } from './aliyunpan-login-dialog';
import {
  NetdiskAccountCard,
  useDebouncedToolOverrides,
} from './netdisk-account-card';
import {
  ProcessorFormRoot,
  ProcessorOptionsToolbar,
} from './processor-form-context';
import {
  ProcessorBentoGrid,
  ProcessorDisclosure,
  ProcessorFlagField,
  ProcessorListField,
  ProcessorNumberField,
  ProcessorSection,
  ProcessorSelectField,
  ProcessorTextField,
  TimeAnchorField,
  UploadProxySection,
  type DisclosureSummaryChip,
} from './processor-form-layout';

type AliyunPanConfig = z.infer<typeof AliyunPanConfigSchema>;

const POLICIES = [
  { value: 'skip', label: <Trans>Skip existing files (default)</Trans> },
  { value: 'overwrite', label: <Trans>Overwrite existing files</Trans> },
  {
    value: 'auto_rename',
    label: <Trans>Auto-rename on conflict</Trans>,
  },
];

const DRIVES = [
  { value: 'default', label: <Trans>Account default drive</Trans> },
  { value: 'backup', label: <Trans>Backup drive</Trans> },
  { value: 'resource', label: <Trans>Resource library</Trans> },
];

const DESTINATION_FIELDS: ReadonlyArray<keyof AliyunPanConfig> = [
  'drive',
  'destination_root',
  'time_anchor',
];

const BEHAVIOR_FIELDS: ReadonlyArray<keyof AliyunPanConfig> = [
  'policy',
  'max_retries',
  'norapid',
  'remove_source_after_upload',
];

const TUNING_FIELDS: ReadonlyArray<keyof AliyunPanConfig> = [
  'parallel',
  'block_size_kb',
  'timeout_secs',
];

const TOOL_FIELDS: ReadonlyArray<keyof AliyunPanConfig> = [
  'binary_path',
  'config_dir',
  'drive_id',
  'args',
];

/**
 * Live `aliyunpan` binary + OAuth session status, quota, active drive switcher,
 * and interactive browser-authorization login / logout actions.
 */
function AliyunPanAccountCard({
  binaryPath,
  configDir,
}: {
  binaryPath?: string;
  configDir?: string;
}) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const [loginOpen, setLoginOpen] = useState(false);

  const overrides = {
    binary_path: binaryPath?.trim() || undefined,
    config_dir: configDir?.trim() || undefined,
  };
  const probedOverrides = useDebouncedToolOverrides(binaryPath, configDir);

  const statusQuery = useQuery({
    queryKey: queryKeys.aliyunPan.status(
      probedOverrides.binary_path ?? '',
      probedOverrides.config_dir ?? '',
    ),
    queryFn: () => getAliyunPanStatus({ data: probedOverrides }),
    staleTime: 30_000,
    refetchOnWindowFocus: false,
    refetchInterval: (query) => (query.state.data?.busy ? 3_000 : false),
  });

  const switchDriveMutation = useMutation({
    mutationFn: (driveId: string) =>
      switchAliyunPanDrive({ data: { ...overrides, drive_id: driveId } }),
    onSuccess: (result) => {
      if (result.success) {
        toast.success(
          result.active_drive_name
            ? i18n._(msg`Switched default drive to ${result.active_drive_name}`)
            : i18n._(msg`Switched default Aliyun Drive space`),
        );
      } else {
        toast.error(
          result.message || i18n._(msg`Failed to switch Aliyun Drive space`),
        );
      }
      void queryClient.invalidateQueries({ queryKey: queryKeys.aliyunPan.all });
    },
    onError: (error) => {
      toast.error(
        error instanceof Error
          ? error.message
          : i18n._(msg`Failed to switch Aliyun Drive space`),
      );
    },
  });

  const logoutMutation = useMutation({
    mutationFn: () => aliyunPanLogout({ data: overrides }),
    onSuccess: (result) => {
      if (result.success) {
        toast.success(i18n._(msg`Logged out of Aliyun Drive`));
      } else {
        toast.error(result.message || i18n._(msg`Aliyun Drive logout failed`));
      }
      void queryClient.invalidateQueries({ queryKey: queryKeys.aliyunPan.all });
    },
    onError: (error) => {
      toast.error(
        error instanceof Error
          ? error.message
          : i18n._(msg`Aliyun Drive logout failed`),
      );
    },
  });

  const status = statusQuery.data;

  return (
    <NetdiskAccountCard
      title={<Trans>Aliyun Drive Account</Trans>}
      status={status}
      isPending={statusQuery.isPending}
      isError={statusQuery.isError}
      isFetching={statusQuery.isFetching}
      onRefresh={() => {
        void statusQuery.refetch();
      }}
      actionsDisabled={Boolean(status?.busy)}
      isLoggingOut={logoutMutation.isPending}
      onLogout={() => logoutMutation.mutate()}
      onOpenLogin={() => setLoginOpen(true)}
      queryErrorMessage={<Trans>Failed to query aliyunpan status.</Trans>}
      binaryMissingMessage={
        <Trans>
          aliyunpan binary not available at{' '}
          <code className="rounded bg-muted px-1 font-mono text-xs">
            {status?.resolved_binary_path}
          </code>
          . Install it or set the binary path under Tool Location below.
        </Trans>
      }
      renderLoggedInMeta={(current) => (
        <>
          {current.nickname && (
            <span className="text-xs font-medium text-foreground">
              {current.nickname}
            </span>
          )}
          {current.active_drive_name && (
            <Badge variant="secondary" className="gap-1 text-[11px]">
              <HardDrive className="size-3" />
              {current.active_drive_name}
            </Badge>
          )}
        </>
      )}
      renderExtraBadges={(current) =>
        current.busy ? (
          <Badge
            variant="outline"
            className="border-amber-500/40 text-amber-500 text-[11px]"
          >
            <Trans>Upload or login in progress</Trans>
          </Badge>
        ) : null
      }
      renderExtraLoggedInActions={(current) =>
        current.drives.length > 1 ? (
          <Select
            value={current.active_drive_id ?? undefined}
            onValueChange={(value) => switchDriveMutation.mutate(value)}
            disabled={current.busy || switchDriveMutation.isPending}
          >
            <SelectTrigger
              className="h-8 w-auto min-w-[160px] text-xs"
              aria-label={i18n._(msg`Account default drive`)}
            >
              <SelectValue placeholder={i18n._(msg`Switch default drive`)} />
            </SelectTrigger>
            <SelectContent>
              {current.drives.map((drive) => (
                <SelectItem key={drive.drive_id} value={drive.drive_id}>
                  {drive.drive_name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null
      }
      loginDialog={
        <AliyunPanLoginDialog
          open={loginOpen}
          onOpenChange={setLoginOpen}
          binaryPath={overrides.binary_path}
          configDir={overrides.config_dir}
        />
      }
    />
  );
}

export function AliyunPanConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<AliyunPanConfig>(pathPrefix);

  const [
    binaryPath,
    configDir,
    driveId,
    parallel,
    blockSizeKb,
    timeoutSecs,
    args,
  ] = useWatch({
    control,
    name: [
      fieldPath('binary_path'),
      fieldPath('config_dir'),
      fieldPath('drive_id'),
      fieldPath('parallel'),
      fieldPath('block_size_kb'),
      fieldPath('timeout_secs'),
      fieldPath('args'),
    ],
  }) as [
    string | undefined,
    string | undefined,
    string | undefined,
    number | undefined,
    number | undefined,
    number | undefined,
    string[] | undefined,
  ];

  const tuningSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (parallel != null) {
      chips.push({
        label: i18n._(msg`${parallel} workers`),
        modified: true,
      });
    }
    if (blockSizeKb != null) {
      chips.push({
        label: `${blockSizeKb} KB`,
        modified: true,
      });
    }
    if (timeoutSecs != null) {
      chips.push({
        label: `${timeoutSecs}s`,
        modified: true,
      });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`CLI defaults`) });
    }
    return chips;
  }, [i18n, parallel, blockSizeKb, timeoutSecs]);

  const toolSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (binaryPath?.trim()) {
      chips.push({ label: binaryPath.trim(), modified: true });
    }
    if (configDir?.trim()) {
      chips.push({ label: i18n._(msg`Custom config dir`), modified: true });
    }
    if (driveId?.trim()) {
      chips.push({ label: i18n._(msg`Custom drive ID`), modified: true });
    }
    const count = Array.isArray(args) ? args.length : 0;
    if (count > 0) {
      chips.push({
        label: i18n._(msg`${count} extra args`),
        modified: true,
      });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`Default paths`) });
    }
    return chips;
  }, [i18n, binaryPath, configDir, driveId, args]);

  return (
    <ProcessorFormRoot
      schema={AliyunPanConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <AliyunPanAccountCard binaryPath={binaryPath} configDir={configDir} />

      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Cloud}
          title={<Trans>Destination</Trans>}
          fields={DESTINATION_FIELDS}
        >
          <ProcessorSelectField
            control={control}
            name={fieldPath('drive')}
            label={<Trans>Target Drive</Trans>}
            placeholder={i18n._(msg`Select drive`)}
            description={
              <Trans>
                Choose which Aliyun Drive space receives uploaded files, or
                follow the account's default drive.
              </Trans>
            }
            options={DRIVES}
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('destination_root')}
            label={<Trans>Destination Folder</Trans>}
            hint={
              <FieldHint label={i18n._(msg`Destination Folder help`)}>
                <p>
                  <Trans>
                    Aliyun Drive folder path. Supports placeholders:{' '}
                    {PLACEHOLDER_TOKENS} and time tokens like %Y/%m/%d.
                  </Trans>
                </p>
                <p>
                  <Trans>
                    Missing folders are created by aliyunpan during upload.
                  </Trans>
                </p>
              </FieldHint>
            }
            description={
              <Trans>
                Aliyun Drive folder the files are uploaded into. Defaults to the
                drive root when empty.
              </Trans>
            }
            placeholder={i18n._(msg`e.g. /rust-srec/{streamer}/%Y-%m`)}
            className="font-mono text-xs"
          />
          <TimeAnchorField
            control={control}
            name={fieldPath('time_anchor')}
            description={
              <Trans>
                Use stream start time to keep a midnight-crossing stream in one
                dated folder and group all segments of a recording together.
              </Trans>
            }
          />
        </ProcessorSection>

        <ProcessorSection
          icon={CloudUpload}
          title={<Trans>Upload Behavior</Trans>}
          fields={BEHAVIOR_FIELDS}
        >
          <div className="grid grid-cols-1 sm:grid-cols-[1fr_110px] gap-3">
            <ProcessorSelectField
              control={control}
              name={fieldPath('policy')}
              label={<Trans>Same-name policy</Trans>}
              placeholder={i18n._(msg`Select policy`)}
              description={
                <Trans>
                  How files that already exist at the destination are handled
                  (-skip / -ow). Skip also makes job retries cheap.
                </Trans>
              }
              options={POLICIES}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('max_retries')}
              label={<Trans>Max Attempts</Trans>}
              hint={
                <FieldHint label={i18n._(msg`Max Attempts help`)}>
                  <p>
                    <Trans>
                      Upload attempts per job before failing. Retries only
                      re-send files without a confirmed result. Ignored when the
                      workflow step sets Attempts above 1.
                    </Trans>
                  </p>
                </FieldHint>
              }
              min={1}
              max={10}
              step={1}
              placeholder="3"
            />
          </div>

          <ProcessorFlagField
            control={control}
            name={fieldPath('norapid')}
            title={<Trans>Disable rapid upload</Trans>}
            description={
              <Trans>
                Skips the rapid-upload (秒传) hash check before transferring
                (-norapid).
              </Trans>
            }
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('remove_source_after_upload')}
            danger
            title={<Trans>Delete local files after upload</Trans>}
            description={
              <Trans>
                Removes each local file once its upload (or skip) is confirmed.
                The local copy is gone afterwards — keep this off unless Aliyun
                Drive is the final destination.
              </Trans>
            }
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <div className="space-y-3">
        <ProcessorDisclosure<AliyunPanConfig>
          id="aliyunpan-tuning"
          icon={Gauge}
          title={<Trans>Transfer Tuning</Trans>}
          summary={tuningSummary}
          fields={TUNING_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <ProcessorNumberField
              control={control}
              name={fieldPath('parallel')}
              label={<Trans>Concurrent Workers</Trans>}
              description={<Trans>Upload concurrency (-p, 1–20).</Trans>}
              min={1}
              max={20}
              step={1}
              placeholder={i18n._(msg`CLI default`)}
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('block_size_kb')}
              label={<Trans>Chunk Size (KB)</Trans>}
              description={<Trans>Part size (-bs, default 10240).</Trans>}
              min={1}
              step={1024}
              placeholder="10240"
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('timeout_secs')}
              label={<Trans>Chunk Timeout (s)</Trans>}
              description={<Trans>Per-chunk timeout (-timeout).</Trans>}
              min={1}
              step={10}
              placeholder={i18n._(msg`CLI default`)}
            />
          </div>
        </ProcessorDisclosure>

        <UploadProxySection control={control} name={fieldPath('proxy_route')} />

        <ProcessorDisclosure<AliyunPanConfig>
          id="aliyunpan-tool"
          icon={Settings2}
          title={<Trans>Tool Location & Extra Arguments</Trans>}
          summary={toolSummary}
          fields={TOOL_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4">
            <ProcessorTextField
              control={control}
              name={fieldPath('binary_path')}
              label={<Trans>Aliyunpan Executable (Optional)</Trans>}
              description={
                <Trans>
                  Falls back to the ALIYUNPAN_PATH environment variable, then
                  PATH lookup.
                </Trans>
              }
              placeholder="aliyunpan"
              className="font-mono text-xs"
            />
            <ProcessorTextField
              control={control}
              name={fieldPath('config_dir')}
              label={<Trans>Config Directory (Optional)</Trans>}
              hint={
                <FieldHint label={i18n._(msg`Config Directory help`)}>
                  <p>
                    <Trans>
                      Directory holding aliyunpan's OAuth session
                      (ALIYUNPAN_CONFIG_DIR). Logging in via the account card
                      above stores the session in the same directory configured
                      here.
                    </Trans>
                  </p>
                </FieldHint>
              }
              description={
                <Trans>
                  Leave empty to use ALIYUNPAN_CONFIG_DIR or aliyunpan's default
                  location.
                </Trans>
              }
              placeholder={i18n._(msg`e.g. /app/config/aliyunpan`)}
              className="font-mono text-xs"
            />
            <ProcessorTextField
              control={control}
              name={fieldPath('drive_id')}
              label={<Trans>Drive ID Override (Optional)</Trans>}
              description={
                <Trans>
                  Explicit drive ID passed via -driveId. Overrides the Target
                  Drive selection when set.
                </Trans>
              }
              placeholder={i18n._(msg`Optional explicit drive ID`)}
              className="font-mono text-xs"
            />
            <ProcessorListField
              control={control}
              name={fieldPath('args')}
              label={<Trans>Additional CLI Flags</Trans>}
              description={
                <Trans>
                  Extra flags inserted before the local file paths on each
                  upload invocation.
                </Trans>
              }
              placeholder={i18n._(msg`Add aliyunpan argument`)}
            />
          </div>
        </ProcessorDisclosure>
      </div>
    </ProcessorFormRoot>
  );
}
