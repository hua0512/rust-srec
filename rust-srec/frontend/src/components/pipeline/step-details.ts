import type { JobPreset, PipelineStep } from '@/api/schemas';
import { resolveProcessorType, type ProcessorType } from './constants';
import { findPresetByName } from './workflows/preset-lookup';

export interface ResolvedStepDetails {
  processor: ProcessorType | null;
  rawProcessor: string | null;
  config: Record<string, unknown>;
  preset: JobPreset | null;
}

/** Resolves an inline or preset step to its effective processor type and config object. */
export function resolveStepDetails(
  step: PipelineStep,
  presets: readonly JobPreset[],
): ResolvedStepDetails {
  if (step.type === 'inline') {
    return {
      processor: resolveProcessorType(step.processor) ?? null,
      rawProcessor: step.processor,
      config: step.config ?? {},
      preset: null,
    };
  }
  const preset =
    step.type === 'preset' ? findPresetByName(presets, step.name) : null;
  return {
    processor: preset ? (resolveProcessorType(preset.processor) ?? null) : null,
    rawProcessor: preset?.processor ?? null,
    config: preset?.config ?? {},
    preset,
  };
}
