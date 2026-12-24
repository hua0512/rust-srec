import { useMemo } from 'react';
import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import {
  Activity,
  Cloud,
  Copy,
  FolderOpen,
  Gauge,
  HardDrive,
  Layers,
  Move,
  RefreshCw,
  Settings2,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { RshipConfigSchema } from '../processor-schemas';
import {
  ProcessorConfigFormProps,
  useProcessorFieldPath,
} from './common-props';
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
  ProcessorSubsectionHeader,
  ProcessorTextField,
  TimeAnchorField,
  UploadProxySection,
  type DisclosureSummaryChip,
} from './processor-form-layout';
import { FieldHint } from './field-hint';
import { PLACEHOLDER_TOKENS } from '../../constants';

type RshipConfig = z.infer<typeof RshipConfigSchema>;

const OPERATIONS = [
  {
    value: 'copy',
    label: (
      <div className="flex items-center gap-2">
        <Copy className="size-3.5 text-emerald-500" />
        <span>
          <Trans>Copy</Trans>
        </span>
        <span className="text-xs text-muted-foreground">
          <Trans>(Preserve source)</Trans>
        </span>
      </div>
    ),
  },
  {
    value: 'move',
    label: (
      <div className="flex items-center gap-2">
        <Move className="size-3.5 text-orange-500" />
        <span>
          <Trans>Move</Trans>
        </span>
        <span className="text-xs text-muted-foreground">
          <Trans>(Delete source)</Trans>
        </span>
      </div>
    ),
  },
  {
    value: 'sync',
    label: (
      <div className="flex items-center gap-2">
        <RefreshCw className="size-3.5 text-blue-500" />
        <span>
          <Trans>Sync</Trans>
        </span>
        <span className="text-xs text-muted-foreground">
          <Trans>(Update batch)</Trans>
        </span>
      </div>
    ),
  },
];

const TARGET_FIELDS: ReadonlyArray<keyof RshipConfig> = [
  'operation',
  'destination_root',
  'time_anchor',
];

const SAFETY_FIELDS: ReadonlyArray<keyof RshipConfig> = [
  'max_retries',
  'checksum',
  'strict_source',
  'drive_stop_on_upload_limit',
];

const THROUGHPUT_FIELDS: ReadonlyArray<keyof RshipConfig> = [
  'bwlimit',
  'transfers',
  'part_concurrency',
  'adaptive',
  'chunk_size',
  'max_buffer_mem',
  'tpslimit',
];

const TOOL_FIELDS: ReadonlyArray<keyof RshipConfig> = [
  'binary_path',
  'config_path',
  'state_dir',
  'args',
];

export function RshipConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<RshipConfig>(pathPrefix);

  const [
    bwlimit,
    transfers,
    adaptive,
    maxBufferMem,
    binaryPath,
    configPath,
    stateDir,
    args,
  ] = useWatch({
    control,
    name: [
      fieldPath('bwlimit'),
      fieldPath('transfers'),
      fieldPath('adaptive'),
      fieldPath('max_buffer_mem'),
      fieldPath('binary_path'),
      fieldPath('config_path'),
      fieldPath('state_dir'),
      fieldPath('args'),
    ],
  }) as [
    string | undefined,
    number | undefined,
    boolean | undefined,
    string | undefined,
    string | undefined,
    string | undefined,
    string | undefined,
    string[] | undefined,
  ];

  const throughputSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (bwlimit?.trim()) {
      chips.push({ label: bwlimit.trim(), modified: true });
    }
    if (transfers != null) {
      chips.push({
        label: i18n._(msg`${transfers} transfers`),
        modified: true,
      });
    }
    if (adaptive) {
      chips.push({ label: i18n._(msg`Adaptive`), modified: true });
    }
    if (maxBufferMem?.trim()) {
      chips.push({ label: maxBufferMem.trim(), modified: true });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`rship defaults`) });
    }
    return chips;
  }, [i18n, bwlimit, transfers, adaptive, maxBufferMem]);

  const toolSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const chips: DisclosureSummaryChip[] = [];
    if (binaryPath?.trim()) {
      chips.push({ label: binaryPath.trim(), modified: true });
    }
    if (configPath?.trim()) {
      chips.push({ label: i18n._(msg`Custom config`), modified: true });
    }
    if (stateDir?.trim()) {
      chips.push({ label: i18n._(msg`Custom state dir`), modified: true });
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
  }, [i18n, binaryPath, configPath, stateDir, args]);

  return (
    <ProcessorFormRoot
      schema={RshipConfigSchema}
      control={control}
      pathPrefix={pathPrefix}
    >
      <ProcessorOptionsToolbar />

      <ProcessorBentoGrid>
        <ProcessorSection
          icon={Cloud}
          title={<Trans>Target Configuration</Trans>}
          fields={TARGET_FIELDS}
        >
          <ProcessorSelectField
            control={control}
            name={fieldPath('operation')}
            label={<Trans>Operation</Trans>}
            placeholder={i18n._(msg`Select operation`)}
            description={
              <Trans>
                Choose how files are transferred to the remote. Sync requires
                multiple batch inputs in a shared directory and updates those
                files on the remote; other remote files are left untouched.
              </Trans>
            }
            options={OPERATIONS}
          />
          <ProcessorTextField
            control={control}
            name={fieldPath('destination_root')}
            label={<Trans>Destination Root</Trans>}
            hint={
              <FieldHint label={i18n._(msg`Destination Root help`)}>
                <p>
                  <Trans>
                    Supports placeholders: {PLACEHOLDER_TOKENS} and time tokens
                    like %Y/%m/%d.
                  </Trans>
                </p>
                <p>
                  <Trans>
                    Configure remotes in rship's config.toml before running
                    uploads (for example via rship auth or rship config add).
                  </Trans>
                </p>
              </FieldHint>
            }
            description={
              <Trans>
                Base path for remote storage. Supports metadata and time
                placeholders.
              </Trans>
            }
            placeholder={i18n._(msg`e.g. gdrive:archive`)}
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
          icon={Settings2}
          title={<Trans>Safety & Retry Policy</Trans>}
          fields={SAFETY_FIELDS}
        >
          <ProcessorNumberField
            control={control}
            name={fieldPath('max_retries')}
            label={<Trans>Max Retries</Trans>}
            description={
              <Trans>
                Number of attempts per job run before failing the upload.
                Ignored when the workflow step sets Attempts above 1.
              </Trans>
            }
            min={1}
            step={1}
            placeholder="3"
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('checksum')}
            title={<Trans>Compare by checksum</Trans>}
            description={
              <Trans>
                Compare existing files by hash instead of size and modification
                time (--checksum).
              </Trans>
            }
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('strict_source')}
            title={<Trans>Snapshot source files before upload</Trans>}
            description={
              <Trans>
                Freeze source files into temporary local snapshots so concurrent
                writes cannot mutate an upload in flight (--strict-source).
              </Trans>
            }
          />
          <ProcessorFlagField
            control={control}
            name={fieldPath('drive_stop_on_upload_limit')}
            title={<Trans>Stop on Google Drive daily upload limit</Trans>}
            description={
              <Trans>
                Abort immediately when Google Drive returns its 750 GiB daily
                upload limit so the upload slot is freed
                (--drive-stop-on-upload-limit).
              </Trans>
            }
          />
        </ProcessorSection>
      </ProcessorBentoGrid>

      <div className="space-y-3">
        <ProcessorDisclosure<RshipConfig>
          id="rship-throughput"
          icon={Gauge}
          title={<Trans>Throughput</Trans>}
          summary={throughputSummary}
          fields={THROUGHPUT_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <div className="space-y-5">
            <div className="space-y-3">
              <ProcessorSubsectionHeader icon={Activity}>
                <Trans>Bandwidth & Rate Limiting</Trans>
              </ProcessorSubsectionHeader>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <ProcessorTextField
                  control={control}
                  name={fieldPath('bwlimit')}
                  label={<Trans>Bandwidth Limit</Trans>}
                  description={
                    <Trans>
                      Sustained transfer bandwidth cap (--bwlimit), e.g. 20M,
                      500K, 1G.
                    </Trans>
                  }
                  placeholder={i18n._(msg`e.g. 20M`)}
                  className="font-mono text-xs"
                />
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('tpslimit')}
                  label={<Trans>TPS Limit</Trans>}
                  description={
                    <Trans>
                      Max API requests per second (--tpslimit). Leave empty or
                      set to 0 for unlimited.
                    </Trans>
                  }
                  min={0}
                  step="any"
                  placeholder={i18n._(msg`0 = unlimited`)}
                />
              </div>
            </div>

            <div className="space-y-3 border-t border-border/40 pt-4">
              <ProcessorSubsectionHeader icon={Layers}>
                <Trans>Concurrency</Trans>
              </ProcessorSubsectionHeader>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('transfers')}
                  label={<Trans>Transfers</Trans>}
                  description={
                    <Trans>Concurrent file transfers (--transfers).</Trans>
                  }
                  min={1}
                  step={1}
                  placeholder={i18n._(msg`rship default: 4`)}
                />
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('part_concurrency')}
                  label={<Trans>Part Concurrency</Trans>}
                  description={
                    <Trans>
                      Parallel multipart streams per file on S3, Azure Blob and
                      local storage (--part-concurrency).
                    </Trans>
                  }
                  min={1}
                  step={1}
                  placeholder={i18n._(msg`e.g. 4`)}
                />
              </div>
              <ProcessorFlagField
                control={control}
                name={fieldPath('adaptive')}
                title={<Trans>Adaptive concurrency</Trans>}
                description={
                  <Trans>
                    Dynamically adjust concurrency across small and large file
                    lanes based on throughput and throttling (--adaptive).
                  </Trans>
                }
              />
            </div>

            <div className="space-y-3 border-t border-border/40 pt-4">
              <ProcessorSubsectionHeader icon={HardDrive}>
                <Trans>Memory & Chunking</Trans>
              </ProcessorSubsectionHeader>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <ProcessorTextField
                  control={control}
                  name={fieldPath('chunk_size')}
                  label={<Trans>Chunk Size</Trans>}
                  description={
                    <Trans>Upload chunk size override (--chunk-size).</Trans>
                  }
                  placeholder={i18n._(msg`e.g. 64M`)}
                  className="font-mono text-xs"
                />
                <ProcessorTextField
                  control={control}
                  name={fieldPath('max_buffer_mem')}
                  label={<Trans>Max Buffer Memory</Trans>}
                  description={
                    <Trans>
                      Hard cap on rship's transfer buffer pool
                      (--max-buffer-mem).
                    </Trans>
                  }
                  placeholder={i18n._(msg`e.g. 64M`)}
                  className="font-mono text-xs"
                />
              </div>
            </div>
          </div>
        </ProcessorDisclosure>

        <UploadProxySection control={control} name={fieldPath('proxy_route')} />

        <ProcessorDisclosure<RshipConfig>
          id="rship-tool"
          icon={FolderOpen}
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
              label={<Trans>rship Executable (Optional)</Trans>}
              description={
                <Trans>
                  Falls back to the RSHIP_PATH environment variable, then PATH
                  lookup.
                </Trans>
              }
              placeholder="rship"
              className="font-mono text-xs"
            />
            <ProcessorTextField
              control={control}
              name={fieldPath('config_path')}
              label={<Trans>Config Path (Optional)</Trans>}
              description={
                <Trans>
                  Path to rship's config.toml (--config). Uses RSHIP_CONFIG or
                  rship's default location when empty.
                </Trans>
              }
              placeholder="/app/config/rship/config.toml"
              className="font-mono text-xs"
            />
            <ProcessorTextField
              control={control}
              name={fieldPath('state_dir')}
              label={<Trans>State Directory (Optional)</Trans>}
              description={
                <Trans>
                  Directory for rship's SQLite WAL resume checkpoints and OAuth
                  tokens (--state-dir). Uses RSHIP_STATE_DIR or rship's default
                  location when empty.
                </Trans>
              }
              placeholder="/app/config/rship/state"
              className="font-mono text-xs"
            />
            <ProcessorListField
              control={control}
              name={fieldPath('args')}
              label={<Trans>Extra Arguments</Trans>}
              description={<Trans>Double click to edit items.</Trans>}
              placeholder={i18n._(msg`Add rship argument`)}
            />
          </div>
        </ProcessorDisclosure>
      </div>
    </ProcessorFormRoot>
  );
}
