import { useMemo } from 'react';
import { useWatch } from 'react-hook-form';
import { z } from 'zod';
import {
  Activity,
  Cloud,
  Copy,
  Gauge,
  Layers,
  Move,
  RefreshCw,
  Settings2,
  Split,
  Terminal,
  Timer,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { RcloneConfigSchema } from '../processor-schemas';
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

type RcloneConfig = z.infer<typeof RcloneConfigSchema>;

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
          <Trans>(Mirror source)</Trans>
        </span>
      </div>
    ),
  },
];

const TARGET_FIELDS: ReadonlyArray<keyof RcloneConfig> = [
  'operation',
  'destination_root',
  'time_anchor',
];

const CONFIG_RETRY_FIELDS: ReadonlyArray<keyof RcloneConfig> = [
  'config_path',
  'max_retries',
];

const THROUGHPUT_FIELDS: ReadonlyArray<keyof RcloneConfig> = [
  'bwlimit',
  'bwlimit_file',
  'transfers',
  'checkers',
  'tpslimit',
  'tpslimit_burst',
  'multi_thread_streams',
  'multi_thread_cutoff',
];

const ARGS_FIELDS: ReadonlyArray<keyof RcloneConfig> = ['args'];

export function RcloneConfigForm({
  control,
  pathPrefix,
}: ProcessorConfigFormProps) {
  const { i18n } = useLingui();
  const fieldPath = useProcessorFieldPath<RcloneConfig>(pathPrefix);

  const [bwlimit, transfers, tpslimit, multiThreadStreams, args] = useWatch({
    control,
    name: [
      fieldPath('bwlimit'),
      fieldPath('transfers'),
      fieldPath('tpslimit'),
      fieldPath('multi_thread_streams'),
      fieldPath('args'),
    ],
  }) as [
    string | undefined,
    number | undefined,
    number | undefined,
    number | undefined,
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
    if (tpslimit != null) {
      chips.push({ label: `${tpslimit} TPS`, modified: true });
    }
    if (multiThreadStreams != null) {
      chips.push({
        label: i18n._(msg`${multiThreadStreams} streams`),
        modified: true,
      });
    }
    if (chips.length === 0) {
      chips.push({ label: i18n._(msg`rclone defaults`) });
    }
    return chips;
  }, [i18n, bwlimit, transfers, tpslimit, multiThreadStreams]);

  const argsSummary = useMemo<DisclosureSummaryChip[]>(() => {
    const count = Array.isArray(args) ? args.length : 0;
    return [
      count > 0
        ? { label: i18n._(msg`${count} extra args`), modified: true }
        : { label: i18n._(msg`None`) },
    ];
  }, [i18n, args]);

  return (
    <ProcessorFormRoot
      schema={RcloneConfigSchema}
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
              <Trans>Choose how files are transferred to the remote.</Trans>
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
                    Keep date and time tokens in your filename template when
                    multiple recordings share one destination folder.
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
            placeholder={i18n._(msg`e.g. gdrive:/videos`)}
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
          title={<Trans>Config & Retry Policy</Trans>}
          fields={CONFIG_RETRY_FIELDS}
        >
          <ProcessorTextField
            control={control}
            name={fieldPath('config_path')}
            label={<Trans>Config Path (Optional)</Trans>}
            description={
              <Trans>
                Path to a custom rclone.conf file. Leave empty to use rclone's
                default configuration.
              </Trans>
            }
            placeholder="/path/to/rclone.conf"
            className="font-mono text-xs"
          />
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
        </ProcessorSection>
      </ProcessorBentoGrid>

      <div className="space-y-3">
        <ProcessorDisclosure<RcloneConfig>
          id="rclone-throughput"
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
                <Trans>Bandwidth</Trans>
              </ProcessorSubsectionHeader>
              <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-4">
                <ProcessorTextField
                  control={control}
                  name={fieldPath('bwlimit')}
                  label={<Trans>Bandwidth Limit</Trans>}
                  hint={
                    <FieldHint label={i18n._(msg`Bandwidth Limit help`)}>
                      <p>
                        <Trans>
                          Units are bytes (default base KiB/s). Use suffixes B,
                          K, M, G, T, P for larger sizes.
                        </Trans>
                      </p>
                      <p>
                        <Trans>Examples:</Trans>
                      </p>
                      <ul className="list-disc space-y-0.5 pl-4">
                        <li>
                          <code>10M</code> —{' '}
                          <Trans>both directions at 10 MiB/s</Trans>
                        </li>
                        <li>
                          <code>10M:100k</code> —{' '}
                          <Trans>upload : download (asymmetric)</Trans>
                        </li>
                        <li>
                          <code>08:00,512k 23:00,off</code> —{' '}
                          <Trans>time-of-day timetable</Trans>
                        </li>
                      </ul>
                      <p className="text-muted-foreground/70">
                        <Trans>
                          Tip: 1 Mbit/s ≈ 0.125M (divide bits by 8).
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>
                      Caps overall transfer bandwidth (rclone --bwlimit).
                    </Trans>
                  }
                  placeholder={i18n._(msg`e.g. 10M`)}
                  className="font-mono text-xs"
                />
                <ProcessorTextField
                  control={control}
                  name={fieldPath('bwlimit_file')}
                  label={<Trans>Per-File Bandwidth Limit</Trans>}
                  hint={
                    <FieldHint
                      label={i18n._(msg`Per-File Bandwidth Limit help`)}
                    >
                      <p>
                        <Trans>
                          Limits each individual file's transfer rate rather
                          than the overall total.
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          Composes with Bandwidth Limit — useful to keep one big
                          file from saturating the whole link while still
                          allowing many small ones to run in parallel.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>
                      Per-file cap (rclone --bwlimit-file). Same syntax as
                      Bandwidth Limit; composes with it.
                    </Trans>
                  }
                  placeholder={i18n._(msg`e.g. 1M`)}
                  className="font-mono text-xs"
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
                  hint={
                    <FieldHint label={i18n._(msg`Transfers help`)}>
                      <p>
                        <Trans>
                          How many files rclone uploads in parallel.
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          Higher = faster on fast connections, but more
                          aggressive on the remote and your CPU. Increase only
                          if your network and provider can handle it.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>Concurrent file transfers (--transfers).</Trans>
                  }
                  min={1}
                  step={1}
                  placeholder={i18n._(msg`rclone default: 4`)}
                />
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('checkers')}
                  label={<Trans>Checkers</Trans>}
                  hint={
                    <FieldHint label={i18n._(msg`Checkers help`)}>
                      <p>
                        <Trans>
                          Parallel integrity checks (e.g. comparing source /
                          destination hashes).
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          Cheap operations, so the default of 8 is usually fine.
                          Increase if you have many small files against a slow
                          remote.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={<Trans>Concurrent checkers (--checkers).</Trans>}
                  min={1}
                  step={1}
                  placeholder={i18n._(msg`rclone default: 8`)}
                />
              </div>
            </div>

            <div className="space-y-3 border-t border-border/40 pt-4">
              <ProcessorSubsectionHeader icon={Timer}>
                <Trans>Rate Limiting</Trans>
              </ProcessorSubsectionHeader>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('tpslimit')}
                  label={<Trans>TPS Limit</Trans>}
                  hint={
                    <FieldHint label={i18n._(msg`TPS Limit help`)}>
                      <p>
                        <Trans>
                          Rate-limits API calls to the remote. Useful when a
                          provider returns 429 "too many requests" under heavy
                          load.
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          <code>0</code> means unlimited (rclone default).
                          Example: set to <code>10</code> if the provider caps
                          you at 10 requests/second.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>
                      Max transactions/second to the remote API (--tpslimit).
                    </Trans>
                  }
                  min={0}
                  step={0.1}
                  placeholder={i18n._(msg`0 = unlimited`)}
                />
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('tpslimit_burst')}
                  label={<Trans>TPS Burst</Trans>}
                  hint={
                    <FieldHint label={i18n._(msg`TPS Burst help`)}>
                      <p>
                        <Trans>
                          How many requests can briefly burst above TPS Limit
                          before throttling kicks in.
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          Default is 1 (no burst). Increase if the provider
                          tolerates short bursts of activity.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>
                      Burst capacity for TPS Limit (--tpslimit-burst).
                    </Trans>
                  }
                  min={0}
                  step={1}
                  placeholder={i18n._(msg`rclone default: 1`)}
                />
              </div>
            </div>

            <div className="space-y-3 border-t border-border/40 pt-4">
              <ProcessorSubsectionHeader icon={Split}>
                <Trans>Multi-Thread Copy</Trans>
              </ProcessorSubsectionHeader>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <ProcessorNumberField
                  control={control}
                  name={fieldPath('multi_thread_streams')}
                  label={<Trans>Streams</Trans>}
                  hint={
                    <FieldHint label={i18n._(msg`Multi-Thread Streams help`)}>
                      <p>
                        <Trans>
                          Splits a single large file into N parallel chunks for
                          faster upload.
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          Only kicks in for files above the Cutoff size. Default
                          is 4. Set to 0 to disable.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>Streams per file (--multi-thread-streams).</Trans>
                  }
                  min={0}
                  step={1}
                  placeholder={i18n._(msg`rclone default: 4`)}
                />
                <ProcessorTextField
                  control={control}
                  name={fieldPath('multi_thread_cutoff')}
                  label={<Trans>Cutoff</Trans>}
                  hint={
                    <FieldHint label={i18n._(msg`Multi-Thread Cutoff help`)}>
                      <p>
                        <Trans>
                          Files smaller than this stay single-threaded.
                          Examples: <code>250M</code>, <code>1G</code>.
                        </Trans>
                      </p>
                      <p>
                        <Trans>
                          Multi-thread upload only helps on large files; on
                          small ones the splitting overhead outweighs the
                          benefit.
                        </Trans>
                      </p>
                    </FieldHint>
                  }
                  description={
                    <Trans>File size threshold (--multi-thread-cutoff).</Trans>
                  }
                  placeholder={i18n._(msg`e.g. 250M`)}
                  className="font-mono text-xs"
                />
              </div>
            </div>
          </div>
        </ProcessorDisclosure>

        <UploadProxySection control={control} name={fieldPath('proxy_route')} />

        <ProcessorDisclosure<RcloneConfig>
          id="rclone-args"
          icon={Terminal}
          title={<Trans>Extra Arguments</Trans>}
          summary={argsSummary}
          fields={ARGS_FIELDS}
          control={control}
          fieldPath={fieldPath}
        >
          <ProcessorListField
            control={control}
            name={fieldPath('args')}
            description={<Trans>Double click to edit items.</Trans>}
            placeholder={i18n._(msg`Add rclone argument`)}
          />
        </ProcessorDisclosure>
      </div>
    </ProcessorFormRoot>
  );
}
