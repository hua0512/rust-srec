import { useMemo, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import { toast } from 'sonner';
import { z } from 'zod';
import { queryKeys } from '@/api/query-keys';
import { Badge } from '@/components/ui/badge';
import { Cloud, CloudUpload, Settings2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { BaiduPcsConfigSchema } from '../processor-schemas';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { FieldHint } from './field-hint';
import { PLACEHOLDER_TOKENS } from '../../constants';
import { getBaiduPcsStatus, baiduPcsLogout } from '@/server/functions/baidupcs';
import { BaiduPcsLoginDialog } from './baidupcs-login-dialog';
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

type BaiduPcsConfig = z.infer<typeof BaiduPcsConfigSchema>;

const POLICIES = [
  { value: 'skip', label: <Trans>Skip existing files (default)</Trans> },
  { value: 'overwrite', label: <Trans>Overwrite existing files</Trans> },
  { value: 'rsync', label: <Trans>Overwrite only when size changed</Trans> },
];

const DESTINATION_FIELDS: ReadonlyArray<keyof BaiduPcsConfig> = [
  'destination_root',
  'time_anchor',
];

const BEHAVIOR_FIELDS: ReadonlyArray<keyof BaiduPcsConfig> = [
  'policy',
  'max_retries',
  'norapid',
  'remove_source_after_upload',
];

const TOOL_FIELDS: ReadonlyArray<keyof BaiduPcsConfig> = [
  'binary_path',
  'config_dir',
  'args',
];

/**
 * Live BaiduPCS-Go binary + login-session status with login/logout actions.
 * Re-probes when the form's binary/config-dir overrides change, since those
 * select which session the upload processor will use.
 */
function BaiduPcsAccountCard({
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
    queryKey: queryKeys.baiduPcs.status(
      probedOverrides.binary_path ?? '',
      probedOverrides.config_dir ?? '',
    ),
    queryFn: () => getBaiduPcsStatus({ data: probedOverrides }),
    staleTime: 30_000,
    refetchOnWindowFocus: false,
  });

  const logoutMutation = useMutation({
    mutationFn: () => baiduPcsLogout({ data: overrides }),
    onSuccess: (result) => {
      if (result.success) {
        toast.success(i18n._(msg`Logged out of Baidu Netdisk`));
      } else {
        toast.error(result.message || i18n._(msg`Baidu Netdisk logout failed`));
      }
      void queryClient.invalidateQueries({ queryKey: queryKeys.baiduPcs.all });
    },
    onError: (error) => {
      toast.error(
        error instanceof Error
          ? error.message
          : i18n._(msg`Baidu Netdisk logout failed`),
      );
    },
  });

  const status = statusQuery.data;

  return (
    <NetdiskAccountCard
      title={<Trans>Baidu Netdisk Account</Trans>}
      status={status}
      isPending={statusQuery.isPending}
      isError={statusQuery.isError}
      isFetching={statusQuery.isFetching}
      onRefresh={() => {
        void statusQuery.refetch();
      }}
      isLoggingOut={logoutMutation.isPending}
      onLogout={() => logoutMutation.mutate()}
      onOpenLogin={() => setLoginOpen(true)}
      queryErrorMessage={<Trans>Failed to query BaiduPCS-Go status.</Trans>}
      binaryMissingMessage={
        <Trans>
          BaiduPCS-Go binary not available at{' '}
          <code className="rounded bg-muted px-1 font-mono text-xs">
            {status?.resolved_binary_path}
          </code>
          . Install it or set the binary path under Tool Location below.
        </Trans>
      }
      renderLoggedInMeta={(current) => (
        <>
          <span className="text-xs font-medium text-foreground">
            {current.username}
          </span>
          {current.uid != null && (
            <span className="text-xs text-muted-foreground">
              UID {current.uid}
            </span>
          )}
        </>
      )}
      renderExtraBadges={(current) =>
        current.has_stored_credentials ? (
          <Badge
            variant="outline"
            className="border-sky-500/30 text-sky-500 text-[11px]"
          >
            <Trans>Auto re-login</Trans>
          </Badge>
        ) : null
      }
      loginDialog={
        <BaiduPcsLoginDialog
          open={loginOpen}
          onOpenChange={setLoginOpen}
          binaryPath={overrides.binary_path}
          configDir={overrides.config_dir}
        />
      }
    />
  );
}

export function BaiduPcsConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<BaiduPcsConfig>(pathPrefix);

  const [binaryPath, configDir, args] = useWatch({
    control,
    name: [
      fieldPath('binary_path'),
      fieldPath('config_dir'),
      fieldPath('args'),
    ],
  }) as [string | undefined, string | undefined, string[] | undefined];

  const toolSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (binaryPath?.trim()) {
      chips.push({ label: binaryPath.trim(), modified: true });
    }
    if (configDir?.trim()) {
      chips.push({ label: i18n._(msg`Custom config dir`), modified: true });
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
  }, [i18n, binaryPath, configDir, args]);

  return (
    <ProcessorFormRoot
      schema={BaiduPcsConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <BaiduPcsAccountCard binaryPath={binaryPath} configDir={configDir} />

      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Cloud}
          title={<Trans>Destination</Trans>}
          fields={DESTINATION_FIELDS}
        >
          <ProcessorTextField
            control={control}
            name={fieldPath('destination_root')}
            label={<Trans>Destination Folder</Trans>}
            hint={
              <FieldHint label={i18n._(msg`Destination Folder help`)}>
                <p>
                  <Trans>
                    Netdisk folder path. Supports placeholders:{' '}
                    {PLACEHOLDER_TOKENS} and time tokens like %Y/%m/%d.
                  </Trans>
                </p>
                <p>
                  <Trans>
                    Missing folders are created by BaiduPCS-Go during upload.
                  </Trans>
                </p>
              </FieldHint>
            }
            description={
              <Trans>
                Baidu Netdisk folder the files are uploaded into. Defaults to
                the netdisk root when empty.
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
                  (--policy). Skip also makes job retries cheap.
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
                (--norapid).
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
                The local copy is gone afterwards — keep this off unless Netdisk
                is the final destination.
              </Trans>
            }
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <div className="space-y-3">
        <UploadProxySection control={control} name={fieldPath('proxy_route')} />

        <ProcessorDisclosure<BaiduPcsConfig>
          id="baidupcs-tool"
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
              label={<Trans>BaiduPCS-Go Executable (Optional)</Trans>}
              description={
                <Trans>
                  Falls back to the BAIDUPCS_PATH environment variable, then
                  PATH lookup.
                </Trans>
              }
              placeholder="BaiduPCS-Go"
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
                      Directory holding BaiduPCS-Go's login session
                      (BAIDUPCS_GO_CONFIG_DIR). Logging in via the account card
                      above stores the session in the same directory configured
                      here.
                    </Trans>
                  </p>
                </FieldHint>
              }
              placeholder={i18n._(msg`e.g. /app/config/BaiduPCS-Go`)}
              className="font-mono text-xs"
            />
          </div>
          <ProcessorListField
            control={control}
            name={fieldPath('args')}
            label={<Trans>Extra Arguments</Trans>}
            description={<Trans>Double click to edit items.</Trans>}
            placeholder={i18n._(msg`Add BaiduPCS-Go argument`)}
          />
        </ProcessorDisclosure>
      </div>
    </ProcessorFormRoot>
  );
}
