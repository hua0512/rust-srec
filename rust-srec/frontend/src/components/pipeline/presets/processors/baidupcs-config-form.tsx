import { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import { toast } from 'sonner';
import { queryKeys } from '@/api/query-keys';
import { Badge } from '@/components/ui/badge';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { type BaiduPcsConfigSchema } from '../processor-schemas';
import { z } from 'zod';
import { Tabs, TabsContent, TabsList } from '@/components/ui/tabs';
import { Cloud, CloudUpload, Settings2, Terminal } from 'lucide-react';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { FieldHint } from './field-hint';
import { PLACEHOLDER_TOKENS } from '../../constants';
import { getBaiduPcsStatus, baiduPcsLogout } from '@/server/functions/baidupcs';
import { BaiduPcsLoginDialog } from './baidupcs-login-dialog';
import {
  NetdiskAccountCard,
  useDebouncedToolOverrides,
} from './netdisk-account-card';
import {
  ErrorDotTabsTrigger,
  ProcessorListField,
  ProcessorNumberField,
  ProcessorSection,
  UploadProxySection,
  ProcessorSelectField,
  ProcessorTextField,
  TimeAnchorField,
  useTabValidationError,
} from './processor-form-layout';

type BaiduPcsConfig = z.infer<typeof BaiduPcsConfigSchema>;

const POLICIES = [
  { value: 'skip', label: <Trans>Skip existing files (default)</Trans> },
  { value: 'overwrite', label: <Trans>Overwrite existing files</Trans> },
  { value: 'rsync', label: <Trans>Overwrite only when size changed</Trans> },
];

const GENERAL_FIELDS: ReadonlyArray<keyof BaiduPcsConfig> = [
  'destination_root',
  'time_anchor',
  'policy',
  'norapid',
  'remove_source_after_upload',
  'max_retries',
  'proxy_route',
];

const ADVANCED_FIELDS: ReadonlyArray<keyof BaiduPcsConfig> = [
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
          . Install it or set the binary path in the Advanced tab.
        </Trans>
      }
      renderLoggedInMeta={(current) => (
        <>
          <span className="text-sm font-medium">{current.username}</span>
          {current.uid != null && (
            <span className="text-xs text-muted-foreground">
              UID {current.uid}
            </span>
          )}
        </>
      )}
      renderExtraBadges={(current) =>
        current.has_stored_credentials ? (
          <Badge variant="outline" className="border-sky-500/30 text-sky-500">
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
  const hasGeneralError = useTabValidationError<BaiduPcsConfig>(
    control,
    fieldPath,
    GENERAL_FIELDS,
  );
  const hasAdvancedError = useTabValidationError<BaiduPcsConfig>(
    control,
    fieldPath,
    ADVANCED_FIELDS,
  );

  const binaryPath = useWatch({
    control,
    name: fieldPath('binary_path'),
  }) as string | undefined;
  const configDir = useWatch({
    control,
    name: fieldPath('config_dir'),
  }) as string | undefined;

  return (
    <div className="w-full space-y-4">
      <BaiduPcsAccountCard binaryPath={binaryPath} configDir={configDir} />

      <Tabs defaultValue="general" className="w-full">
        <TabsList className="grid w-full grid-cols-2 mb-4 bg-muted/20 p-1">
          <ErrorDotTabsTrigger value="general" hasError={hasGeneralError}>
            <Trans>General</Trans>
          </ErrorDotTabsTrigger>
          <ErrorDotTabsTrigger value="advanced" hasError={hasAdvancedError}>
            <Trans>Advanced</Trans>
          </ErrorDotTabsTrigger>
        </TabsList>

        <TabsContent value="general" className="space-y-4">
          <ProcessorSection
            icon={Cloud}
            iconClassName="text-primary"
            title={<Trans>Destination</Trans>}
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
              className="font-mono text-sm"
            />
            <TimeAnchorField
              control={control}
              name={fieldPath('time_anchor')}
              description={
                <Trans>
                  Use stream start time to keep a midnight-crossing stream in
                  one dated folder and group all segments of a session together.
                </Trans>
              }
            />
          </ProcessorSection>

          <ProcessorSection
            icon={CloudUpload}
            iconClassName="text-primary"
            title={<Trans>Upload Behavior</Trans>}
          >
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
            <FlagFormField
              fieldName={fieldPath('norapid')}
              title={<Trans>Disable rapid upload</Trans>}
              description={
                <Trans>
                  Skips the rapid-upload (秒传) hash check before transferring
                  (--norapid).
                </Trans>
              }
            />
            <FlagFormField
              fieldName={fieldPath('remove_source_after_upload')}
              title={<Trans>Delete local files after upload</Trans>}
              className="border-destructive/30 bg-destructive/5"
              description={
                <Trans>
                  Removes each local file once its upload (or skip) is
                  confirmed. The local copy is gone afterwards — keep this off
                  unless Netdisk is the final destination.
                </Trans>
              }
            />
            <ProcessorNumberField
              control={control}
              name={fieldPath('max_retries')}
              label={<Trans>Max Attempts</Trans>}
              description={
                <Trans>
                  Upload attempts per job before failing. Retries only re-send
                  files without a confirmed result. Ignored when the workflow
                  step sets Attempts above 1.
                </Trans>
              }
              min={1}
              max={10}
              step={1}
              placeholder="3"
            />
          </ProcessorSection>

          <UploadProxySection
            control={control}
            name={fieldPath('proxy_route')}
          />
        </TabsContent>

        <TabsContent value="advanced" className="space-y-4">
          <ProcessorSection
            icon={Settings2}
            iconClassName="text-primary"
            title={<Trans>Tool Location</Trans>}
          >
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
              className="font-mono text-sm"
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
              className="font-mono text-sm"
            />
          </ProcessorSection>

          <ProcessorSection
            icon={Terminal}
            iconClassName="text-primary"
            title={<Trans>Extra Arguments</Trans>}
          >
            <ProcessorListField
              control={control}
              name={fieldPath('args')}
              description={<Trans>Double click to edit items.</Trans>}
              placeholder={i18n._(msg`Add BaiduPCS-Go argument`)}
            />
          </ProcessorSection>
        </TabsContent>
      </Tabs>
    </div>
  );
}
