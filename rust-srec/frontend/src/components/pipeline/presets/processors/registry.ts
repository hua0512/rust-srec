import { z } from 'zod';
import { lazy, ComponentType } from 'react';
import {
  RemuxConfigSchema,
  MergeConfigSchema,
  RcloneConfigSchema,
  RshipConfigSchema,
  BaiduPcsConfigSchema,
  AliyunPanConfigSchema,
  CloudDrive2ConfigSchema,
  ThumbnailConfigSchema,
  AudioExtractConfigSchema,
  CompressionConfigSchema,
  CopyMoveConfigSchema,
  StrmConfigSchema,
  DeleteConfigSchema,
  MetadataConfigSchema,
  ExecuteConfigSchema,
  DanmakuFactoryConfigSchema,
  AssBurninConfigSchema,
} from '../processor-schemas';

// Lazy load large form components for code splitting
const RemuxConfigForm = lazy(() =>
  import('./remux-config-form').then((m) => ({ default: m.RemuxConfigForm })),
);
const RcloneConfigForm = lazy(() =>
  import('./rclone-config-form').then((m) => ({ default: m.RcloneConfigForm })),
);
const RshipConfigForm = lazy(() =>
  import('./rship-config-form').then((m) => ({ default: m.RshipConfigForm })),
);
const BaiduPcsConfigForm = lazy(() =>
  import('./baidupcs-config-form').then((m) => ({
    default: m.BaiduPcsConfigForm,
  })),
);
const AliyunPanConfigForm = lazy(() =>
  import('./aliyunpan-config-form').then((m) => ({
    default: m.AliyunPanConfigForm,
  })),
);
const CloudDrive2ConfigForm = lazy(() =>
  import('./clouddrive2-config-form').then((m) => ({
    default: m.CloudDrive2ConfigForm,
  })),
);
const DanmakuFactoryConfigForm = lazy(() =>
  import('./danmaku-factory-config-form').then((m) => ({
    default: m.DanmakuFactoryConfigForm,
  })),
);
const AssBurninConfigForm = lazy(() =>
  import('./ass-burnin-config-form').then((m) => ({
    default: m.AssBurninConfigForm,
  })),
);
// Smaller forms can be imported directly
import { MergeConfigForm } from './merge-config-form';
import { ThumbnailConfigForm } from './thumbnail-config-form';
import { AudioExtractConfigForm } from './audio-extract-config-form';
import { CompressionConfigForm } from './compression-config-form';
import { CopyMoveConfigForm } from './copy-move-config-form';
import { StrmConfigForm } from './strm-config-form';
import { DeleteConfigForm } from './delete-config-form';
import { MetadataConfigForm } from './metadata-config-form';
import { ExecuteConfigForm } from './execute-config-form';

import { ProcessorConfigFormProps } from './common-props';
import { getSchemaDefaultValues } from './processor-form-context';
import {
  PROCESSOR_META,
  resolveProcessorType,
  type ProcessorType,
} from '../../constants';
import { type MessageDescriptor } from '@lingui/core';

interface ProcessorDefinition {
  schema: z.ZodType;
  component: ComponentType<ProcessorConfigFormProps>;
  label: MessageDescriptor;
}

const PROCESSOR_REGISTRY: Record<ProcessorType, ProcessorDefinition> = {
  remux: {
    ...PROCESSOR_META.remux,
    schema: RemuxConfigSchema,
    component: RemuxConfigForm,
  },
  merge: {
    ...PROCESSOR_META.merge,
    schema: MergeConfigSchema,
    component: MergeConfigForm,
  },
  thumbnail: {
    ...PROCESSOR_META.thumbnail,
    schema: ThumbnailConfigSchema,
    component: ThumbnailConfigForm,
  },
  audio_extract: {
    ...PROCESSOR_META.audio_extract,
    schema: AudioExtractConfigSchema,
    component: AudioExtractConfigForm,
  },
  compression: {
    ...PROCESSOR_META.compression,
    schema: CompressionConfigSchema,
    component: CompressionConfigForm,
  },
  copy_move: {
    ...PROCESSOR_META.copy_move,
    schema: CopyMoveConfigSchema,
    component: CopyMoveConfigForm,
  },
  strm: {
    ...PROCESSOR_META.strm,
    schema: StrmConfigSchema,
    component: StrmConfigForm,
  },
  delete: {
    ...PROCESSOR_META.delete,
    schema: DeleteConfigSchema,
    component: DeleteConfigForm,
  },
  metadata: {
    ...PROCESSOR_META.metadata,
    schema: MetadataConfigSchema,
    component: MetadataConfigForm,
  },
  rclone: {
    ...PROCESSOR_META.rclone,
    schema: RcloneConfigSchema,
    component: RcloneConfigForm,
  },
  rship: {
    ...PROCESSOR_META.rship,
    schema: RshipConfigSchema,
    component: RshipConfigForm,
  },
  baidupcs: {
    ...PROCESSOR_META.baidupcs,
    schema: BaiduPcsConfigSchema,
    component: BaiduPcsConfigForm,
  },
  aliyunpan: {
    ...PROCESSOR_META.aliyunpan,
    schema: AliyunPanConfigSchema,
    component: AliyunPanConfigForm,
  },
  clouddrive2: {
    ...PROCESSOR_META.clouddrive2,
    schema: CloudDrive2ConfigSchema,
    component: CloudDrive2ConfigForm,
  },
  execute: {
    ...PROCESSOR_META.execute,
    schema: ExecuteConfigSchema,
    component: ExecuteConfigForm,
  },
  danmaku_factory: {
    ...PROCESSOR_META.danmaku_factory,
    schema: DanmakuFactoryConfigSchema,
    component: DanmakuFactoryConfigForm,
  },
  ass_burnin: {
    ...PROCESSOR_META.ass_burnin,
    schema: AssBurninConfigSchema,
    component: AssBurninConfigForm,
  },
};

export const getProcessorDefinition = (
  processorName: string,
): ProcessorDefinition | undefined => {
  const type = resolveProcessorType(processorName);
  return type ? PROCESSOR_REGISTRY[type] : undefined;
};

/**
 * What a processor config form starts from: `config` over the schema defaults, with every other
 * key of the schema present as `undefined`.
 *
 * The config inputs register their fields, and react-hook-form writes each one into the form
 * values. A key the starting value lacks is then a new `undefined` key, and since react-hook-form
 * compares key counts, the form stays changed after an edit is undone. A field that cannot be
 * filled without input, such as a required destination, starts `undefined` as well.
 */
export function getProcessorFormValues(
  definition: ProcessorDefinition | null | undefined,
  config?: unknown,
): Record<string, unknown> {
  const seeded = getSchemaDefaultValues(definition?.schema);
  return config !== null && typeof config === 'object' && !Array.isArray(config)
    ? { ...seeded, ...config }
    : seeded;
}

/**
 * The config a processor runs with when nothing is set, as {@link getProcessorFormValues}
 * seeds it. `undefined` without a definition or when the schema cannot be satisfied without
 * user input.
 */
export function getProcessorDefaultConfig(
  definition: ProcessorDefinition | null | undefined,
): Record<string, unknown> | undefined {
  return definition?.schema.safeParse({}).success
    ? getProcessorFormValues(definition)
    : undefined;
}
