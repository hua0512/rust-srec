import type { FileKind } from '@/api/schemas';
import { resolveProcessorType, type ProcessorType } from './constants';

type StepConfig = Record<string, unknown>;

/** A file a pipeline works with, as far as it can be known before it runs. */
export interface PipelineFile {
  /** `any` stands for files whose kind is not known. */
  kind: FileKind | 'any';
  /** Format as shown to users, such as `MP4`; absent when unknown. */
  format?: string;
  /** What a video is to the user. */
  video?: 'original' | 'converted' | 'merged' | 'burned';
  /** The file it was made from, when it was made from exactly one. */
  from?: PipelineFile;
  /** Set when it lies in the folder a "Copy or move" step uses, not the recording folder. */
  folder?: OutputDestination;
  /** The file it is a plain copy of. */
  copyOf?: PipelineFile;
  /** The cloud folders an upload has sent it to. */
  uploadedTo?: readonly CloudDestination[];
  /** Made while "Part + chat ready" ran for its part. */
  madeWithChat?: boolean;
  /** Deleted or moved away. */
  removed?: boolean;
}

type CloudService =
  | 'rclone'
  | 'rship'
  | 'baidupcs'
  | 'aliyunpan'
  | 'clouddrive2';

export interface CloudDestination {
  kind: 'cloud';
  service: CloudService;
  target?: string;
}

export type OutputDestination =
  | CloudDestination
  | { kind: 'folder'; target?: string };

/** What one step does with the files it receives. */
export interface FileEffects {
  /** The kinds it works on. It skips files of any other kind. */
  worksOn: readonly FileKind[] | 'all';
  /** The only formats it works on. */
  formats?: ReadonlySet<string>;
  /** It does its work only when it also receives one of these kinds. */
  needs?: readonly FileKind[];
  /** The file it writes for each one it works on, for later steps to receive. */
  writes?: (input: PipelineFile) => Omit<PipelineFile, 'from'>;
  /** It writes a single file for all of them together. */
  joins?: boolean;
  /** Which received files go to the next step, next to the ones it writes. */
  handsOn: 'nothing' | 'skipped' | 'everything';
  /** A kind it never hands on. */
  withholds?: FileKind;
  /** The kinds it deletes or moves away once its work is done. */
  removes: readonly FileKind[] | 'all';
  /** It leaves the files "Part + chat ready" made where they are. */
  sparesFilesMadeWithChat?: boolean;
  /** It leaves a file where it is when the remote already has one of that name. */
  sparesUploadedFiles?: boolean;
  /** Where it sends the files it works on, or writes files no later step receives. */
  sendsTo?: OutputDestination;
}

function text(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined;
  return value.trim() || undefined;
}

function format(value: unknown): string | undefined {
  return text(value)?.replace(/^\./, '').toUpperCase();
}

function isMove(config: StepConfig): boolean {
  return text(config.operation)?.toLowerCase() === 'move';
}

function upload(
  service: CloudService,
  config: StepConfig,
  removesLocal: boolean,
): FileEffects {
  return {
    worksOn: 'all',
    handsOn: 'everything',
    removes: removesLocal ? 'all' : [],
    sendsTo: {
      kind: 'cloud',
      service,
      target: text(config.destination_root),
    },
  };
}

function netdiskUpload(
  service: 'baidupcs' | 'aliyunpan' | 'clouddrive2',
  config: StepConfig,
): FileEffects {
  return {
    ...upload(service, config, config.remove_source_after_upload === true),
    // CloudDrive2 skips a file of the same name and size under every policy.
    sparesUploadedFiles:
      service === 'clouddrive2' ||
      (config.policy !== 'overwrite' && config.policy !== 'auto_rename'),
  };
}

/** The formats the backend's metadata processor can write tags to. */
const TAGGABLE_FORMATS: ReadonlySet<string> = new Set([
  'MP4',
  'M4A',
  'M4V',
  'MKV',
  'WEBM',
  'MOV',
  'FLV',
  'AVI',
  'MP3',
  'OGG',
  'OPUS',
  'FLAC',
]);

/**
 * What every processor does with files, under its saved config. This is the only place in the
 * frontend that knows it. It follows the backend's preview simulator
 * (`srec-pipeline/src/manager/preview.rs`) and the processors in `srec-processors`, so a change to
 * what one of them reads, writes, passes on or deletes belongs here too.
 */
const FILE_EFFECTS: Record<ProcessorType, (config: StepConfig) => FileEffects> =
  {
    remux: (config) => ({
      worksOn: ['video', 'audio'],
      writes: (input) => ({
        ...converted(input),
        format: format(config.format) ?? 'MP4',
      }),
      handsOn: 'skipped',
      removes:
        config.remove_input_on_success === true ? ['video', 'audio'] : [],
    }),
    merge: (config) => ({
      worksOn: ['video'],
      writes: (input) => ({
        kind: 'video',
        video: 'merged',
        format: format(config.format) ?? input.format,
      }),
      joins: true,
      handsOn: config.passthrough_non_video === false ? 'nothing' : 'skipped',
      removes: config.remove_input_on_success === true ? ['video'] : [],
    }),
    thumbnail: () => ({
      worksOn: ['video'],
      writes: () => ({ kind: 'image', format: 'JPG' }),
      handsOn: 'skipped',
      removes: [],
    }),
    audio_extract: (config) => ({
      worksOn: ['video', 'audio'],
      writes: () => {
        // Without a format the stream is copied into a container that fits its codec, which is
        // only known once the file exists.
        const chosen = format(config.format);
        return { kind: 'audio', format: chosen === 'AAC' ? 'M4A' : chosen };
      },
      handsOn: 'skipped',
      removes: [],
    }),
    danmaku_factory: (config) => ({
      worksOn: ['chat'],
      writes: () => ({ kind: 'subtitle', format: 'ASS' }),
      handsOn: config.passthrough_inputs === false ? 'nothing' : 'everything',
      removes: config.delete_source_xml_on_success === true ? ['chat'] : [],
    }),
    ass_burnin: (config) => ({
      worksOn: ['video'],
      // A chat file will do, because the step also looks for subtitles next to it.
      needs: ['subtitle', 'chat'],
      writes: (input) => ({
        kind: 'video',
        video: 'burned',
        format: format(config.output_extension) ?? input.format,
      }),
      handsOn: config.passthrough_inputs === false ? 'nothing' : 'everything',
      withholds:
        config.exclude_ass_from_passthrough === true ? 'subtitle' : undefined,
      removes: [
        ...(config.delete_source_videos_on_success === true
          ? (['video'] as const)
          : []),
        ...(config.delete_source_ass_on_success === true
          ? (['subtitle'] as const)
          : []),
      ],
    }),
    compression: (config) => ({
      worksOn: 'all',
      writes: () => ({
        kind: 'archive',
        format:
          text(config.format)?.toLowerCase() === 'targz' ? 'TAR.GZ' : 'ZIP',
      }),
      joins: true,
      handsOn: 'nothing',
      removes: [],
    }),
    metadata: (config) => ({
      worksOn: ['video', 'audio'],
      formats: TAGGABLE_FORMATS,
      writes: (input) => ({ ...converted(input), format: input.format }),
      handsOn: 'skipped',
      removes:
        config.remove_input_on_success === true ? ['video', 'audio'] : [],
    }),
    rclone: (config) => upload('rclone', config, isMove(config)),
    rship: (config) => upload('rship', config, isMove(config)),
    baidupcs: (config) => netdiskUpload('baidupcs', config),
    aliyunpan: (config) => netdiskUpload('aliyunpan', config),
    clouddrive2: (config) => netdiskUpload('clouddrive2', config),
    copy_move: (config) => {
      const folder: OutputDestination = {
        kind: 'folder',
        target: text(config.destination),
      };
      return {
        worksOn: 'all',
        // Later steps get the files at the destination, not the ones in the recording folder.
        writes: (input) => ({
          kind: input.kind,
          format: input.format,
          video: input.video,
          folder,
          copyOf: input.copyOf ?? input,
        }),
        handsOn: 'nothing',
        removes: isMove(config) ? 'all' : [],
        sendsTo: folder,
      };
    },
    strm: (config) => ({
      worksOn:
        config.copy_companions === true
          ? ['video', 'audio', 'image', 'chat', 'subtitle']
          : ['video', 'audio'],
      handsOn: 'everything',
      removes: [],
      sendsTo: { kind: 'folder', target: text(config.destination) },
    }),
    delete: (config) => ({
      worksOn: 'all',
      handsOn: 'nothing',
      removes: 'all',
      sparesFilesMadeWithChat: config.include_paired_outputs !== true,
    }),
    execute: (config) =>
      text(config.scan_output_dir)
        ? {
            // The files that appear in the scanned folder replace the received ones.
            worksOn: 'all',
            writes: () => ({ kind: 'any' }),
            joins: true,
            handsOn: 'nothing',
            removes: [],
          }
        : { worksOn: 'all', handsOn: 'everything', removes: [] },
  };

/** A new version of `input`; one made from a merged or burned video is still that to the user. */
function converted(input: PipelineFile): Omit<PipelineFile, 'from'> {
  if (input.kind === 'audio') return { kind: 'audio' };
  return {
    kind: 'video',
    video:
      input.video === 'merged' || input.video === 'burned'
        ? input.video
        : 'converted',
  };
}

export function fileEffects(
  processor: ProcessorType,
  config: StepConfig,
): FileEffects {
  return FILE_EFFECTS[processor](config);
}

/** True when a step with these effects deletes or moves away local files. */
export function removesFiles({ removes }: FileEffects): boolean {
  return removes === 'all' || removes.length > 0;
}

/**
 * True when the processor writes files of its own, so a `delete` after it removes what it made
 * rather than the files it was given.
 */
export function writesNewFiles(processor: string): boolean {
  const type = resolveProcessorType(processor);
  return type !== undefined && fileEffects(type, {}).writes !== undefined;
}
