import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import type { FfmpegCapabilities } from '@/api/schemas/ffmpeg';

export type VideoEncodingMode = 'remux' | 'burnin';

export interface PresetOption {
  value: string;
  label: string;
  hint?: MessageDescriptor;
}

export interface CodecOption {
  value: string;
  label: string;
}

export interface HwaccelOption {
  value: string;
  label: MessageDescriptor;
}

export type CodecFamily =
  | 'copy'
  | 'software'
  | 'software_no_preset'
  | 'svtav1'
  | 'nvenc'
  | 'av1nvenc'
  | 'qsv'
  | 'vaapi'
  | 'vaapi_wide'
  | 'videotoolbox'
  | 'amf'
  | 'av1amf'
  | 'vulkan'
  | 'av1vulkan'
  | 'custom';

export const HWACCEL_OPTIONS: readonly HwaccelOption[] = [
  { value: 'none', label: msg`None (CPU)` },
  { value: 'cuda', label: msg`CUDA (NVIDIA)` },
  { value: 'qsv', label: msg`QSV (Intel)` },
  { value: 'vaapi', label: msg`VA-API (Linux Intel / AMD)` },
  { value: 'videotoolbox', label: msg`VideoToolbox (macOS)` },
  { value: 'd3d11va', label: msg`D3D11VA / AMF (Windows AMD)` },
  { value: 'vulkan', label: msg`Vulkan Video (Cross-platform)` },
];

export const SOFTWARE_PRESETS: PresetOption[] = [
  { value: 'ultrafast', label: 'Ultrafast' },
  { value: 'superfast', label: 'Superfast' },
  { value: 'veryfast', label: 'Veryfast' },
  { value: 'faster', label: 'Faster' },
  { value: 'fast', label: 'Fast' },
  { value: 'medium', label: 'Medium' },
  { value: 'slow', label: 'Slow' },
  { value: 'slower', label: 'Slower' },
  { value: 'veryslow', label: 'Veryslow' },
];

const QSV_PRESETS: PresetOption[] = [
  { value: 'veryfast', label: 'Veryfast', hint: msg`Fastest` },
  { value: 'faster', label: 'Faster' },
  { value: 'fast', label: 'Fast' },
  { value: 'medium', label: 'Medium', hint: msg`Default` },
  { value: 'slow', label: 'Slow' },
  { value: 'slower', label: 'Slower' },
  { value: 'veryslow', label: 'Veryslow', hint: msg`Best quality` },
];

const COMMON_NVENC_PRESETS: PresetOption[] = [
  { value: 'fast', label: 'Fast' },
  { value: 'medium', label: 'Medium' },
  { value: 'slow', label: 'Slow' },
];

const P_PRESETS: PresetOption[] = [
  { value: 'p1', label: 'P1', hint: msg`Fastest` },
  { value: 'p2', label: 'P2' },
  { value: 'p3', label: 'P3' },
  { value: 'p4', label: 'P4', hint: msg`Default` },
  { value: 'p5', label: 'P5' },
  { value: 'p6', label: 'P6' },
  { value: 'p7', label: 'P7', hint: msg`Best quality` },
];

const AMF_PRESETS: PresetOption[] = [
  { value: 'speed', label: 'Speed', hint: msg`Fastest` },
  { value: 'balanced', label: 'Balanced', hint: msg`Default` },
  { value: 'quality', label: 'Quality', hint: msg`Best quality` },
];

const AV1_AMF_PRESETS: PresetOption[] = [
  { value: 'speed', label: 'Speed', hint: msg`Fastest` },
  { value: 'balanced', label: 'Balanced', hint: msg`Default` },
  { value: 'quality', label: 'Quality' },
  { value: 'high_quality', label: 'High Quality', hint: msg`Best quality` },
];

const SVTAV1_PRESETS: PresetOption[] = Array.from({ length: 14 }, (_, idx) => {
  const num = 13 - idx;
  const value = String(num);
  if (num === 13) return { value, label: value, hint: msg`Fastest` };
  if (num === 6) return { value, label: value, hint: msg`Default` };
  if (num === 0) return { value, label: value, hint: msg`Best quality` };
  return { value, label: value };
});

export const REMUX_SOFTWARE_CODECS: readonly CodecOption[] = [
  { value: 'h264', label: 'H.264 (libx264)' },
  { value: 'h265', label: 'H.265 / HEVC (libx265)' },
  { value: 'vp9', label: 'VP9 (libvpx-vp9)' },
  { value: 'av1', label: 'AV1 (libaom-av1)' },
  { value: 'libsvtav1', label: 'AV1 (SVT-AV1)' },
];

export const BURNIN_SOFTWARE_CODECS: readonly CodecOption[] = [
  { value: 'libx264', label: 'H.264 (libx264)' },
  { value: 'libx265', label: 'H.265 / HEVC (libx265)' },
  { value: 'libsvtav1', label: 'AV1 (SVT-AV1)' },
  { value: 'libvpx-vp9', label: 'VP9 (libvpx-vp9)' },
  { value: 'libaom-av1', label: 'AV1 (libaom-av1)' },
];

const AMF_CODECS: readonly CodecOption[] = [
  { value: 'h264_amf', label: 'H.264 AMF (AMD)' },
  { value: 'hevc_amf', label: 'H.265 / HEVC AMF (AMD)' },
  { value: 'av1_amf', label: 'AV1 AMF (AMD RX 7000+)' },
];

const REMUX_HW_CODECS: Record<string, readonly CodecOption[]> = {
  cuda: [
    { value: 'h264nvenc', label: 'H.264 NVENC (NVIDIA)' },
    { value: 'hevcnvenc', label: 'H.265 / HEVC NVENC (NVIDIA)' },
    { value: 'av1nvenc', label: 'AV1 NVENC (NVIDIA RTX 4000+)' },
  ],
  qsv: [
    { value: 'h264_qsv', label: 'H.264 QSV (Intel)' },
    { value: 'hevc_qsv', label: 'H.265 / HEVC QSV (Intel)' },
    { value: 'av1_qsv', label: 'AV1 QSV (Intel Arc / Core Ultra+)' },
    { value: 'vp9_qsv', label: 'VP9 QSV (Intel)' },
  ],
  vaapi: [
    { value: 'h264_vaapi', label: 'H.264 VA-API (Intel / AMD)' },
    { value: 'hevc_vaapi', label: 'H.265 / HEVC VA-API (Intel / AMD)' },
    { value: 'av1_vaapi', label: 'AV1 VA-API (Intel Arc / AMD RDNA 3+)' },
    { value: 'vp9_vaapi', label: 'VP9 VA-API (Intel / AMD)' },
  ],
  videotoolbox: [
    { value: 'h264_videotoolbox', label: 'H.264 VideoToolbox (macOS)' },
    { value: 'hevc_videotoolbox', label: 'H.265 / HEVC VideoToolbox (macOS)' },
  ],
  d3d11va: AMF_CODECS,
  amf: AMF_CODECS,
  vulkan: [
    { value: 'h264_vulkan', label: 'H.264 Vulkan Video' },
    { value: 'hevc_vulkan', label: 'H.265 / HEVC Vulkan Video' },
    { value: 'av1_vulkan', label: 'AV1 Vulkan Video' },
  ],
};

const BURNIN_NVENC_CODECS: readonly CodecOption[] = [
  { value: 'h264_nvenc', label: 'H.264 NVENC (NVIDIA)' },
  { value: 'hevc_nvenc', label: 'H.265 / HEVC NVENC (NVIDIA)' },
  { value: 'av1_nvenc', label: 'AV1 NVENC (NVIDIA RTX 4000+)' },
];

const VIDEO_CODEC_SUMMARY_LABELS: Record<string, string> = {
  h264: 'H.264',
  libx264: 'H.264',
  h265: 'H.265',
  hevc: 'H.265',
  libx265: 'H.265',
  vp9: 'VP9',
  'libvpx-vp9': 'VP9',
  av1: 'AV1',
  'libaom-av1': 'AV1',
  libsvtav1: 'SVT-AV1',
  svtav1: 'SVT-AV1',
  h264nvenc: 'NVENC H.264',
  h264_nvenc: 'NVENC H.264',
  hevcnvenc: 'NVENC HEVC',
  hevc_nvenc: 'NVENC HEVC',
  av1nvenc: 'NVENC AV1',
  av1_nvenc: 'NVENC AV1',
  h264_qsv: 'QSV H.264',
  hevc_qsv: 'QSV HEVC',
  av1_qsv: 'QSV AV1',
  vp9_qsv: 'QSV VP9',
  h264_vaapi: 'VA-API H.264',
  hevc_vaapi: 'VA-API HEVC',
  av1_vaapi: 'VA-API AV1',
  vp9_vaapi: 'VA-API VP9',
  h264_videotoolbox: 'VideoToolbox H.264',
  hevc_videotoolbox: 'VideoToolbox HEVC',
  h264_amf: 'AMF H.264',
  hevc_amf: 'AMF HEVC',
  av1_amf: 'AMF AV1',
  h264_vulkan: 'Vulkan H.264',
  hevc_vulkan: 'Vulkan HEVC',
  av1_vulkan: 'Vulkan AV1',
};

export function getVideoCodecSummaryLabel(codec: string): string {
  const key = codec.trim().toLowerCase();
  return VIDEO_CODEC_SUMMARY_LABELS[key] ?? codec.toUpperCase();
}

export function normalizeHwaccel(hwaccel: string | undefined): string {
  const trimmed = hwaccel?.trim().toLowerCase() ?? '';
  return !trimmed || trimmed === 'none' ? 'none' : trimmed;
}

export function getSoftwareCodecs(
  mode: VideoEncodingMode,
): readonly CodecOption[] {
  return mode === 'remux' ? REMUX_SOFTWARE_CODECS : BURNIN_SOFTWARE_CODECS;
}

export function getHardwareCodecsForHwaccel(
  hwaccel: string | undefined,
  mode: VideoEncodingMode = 'remux',
): readonly CodecOption[] {
  const key = normalizeHwaccel(hwaccel);
  if (key === 'cuda' && mode === 'burnin') {
    return BURNIN_NVENC_CODECS;
  }
  return REMUX_HW_CODECS[key] ?? [];
}

export function getCodecFamily(codec: string | undefined): CodecFamily {
  const normalized = codec?.trim().toLowerCase() ?? 'copy';
  if (!normalized || normalized === 'copy') return 'copy';
  if (
    normalized === 'h264' ||
    normalized === 'h265' ||
    normalized === 'hevc' ||
    normalized === 'libx264' ||
    normalized === 'libx264rgb' ||
    normalized === 'libx265'
  ) {
    return 'software';
  }
  if (
    normalized === 'vp9' ||
    normalized === 'av1' ||
    normalized === 'libvpx-vp9' ||
    normalized === 'libaom-av1'
  ) {
    return 'software_no_preset';
  }
  if (normalized === 'libsvtav1' || normalized === 'svtav1') return 'svtav1';
  if (normalized === 'av1nvenc' || normalized === 'av1_nvenc') {
    return 'av1nvenc';
  }
  if (normalized.endsWith('nvenc')) return 'nvenc';
  if (normalized.endsWith('qsv')) return 'qsv';
  if (
    normalized === 'av1_vaapi' ||
    normalized === 'av1vaapi' ||
    normalized === 'vp9_vaapi' ||
    normalized === 'vp9vaapi'
  ) {
    return 'vaapi_wide';
  }
  if (normalized.endsWith('vaapi')) return 'vaapi';
  if (normalized.endsWith('videotoolbox')) return 'videotoolbox';
  if (normalized === 'av1_amf' || normalized === 'av1amf') return 'av1amf';
  if (normalized.endsWith('amf')) return 'amf';
  if (normalized === 'av1_vulkan' || normalized === 'av1vulkan') {
    return 'av1vulkan';
  }
  if (normalized.endsWith('vulkan')) return 'vulkan';
  return 'custom';
}

export function getRequiredHwaccelForFamily(
  family: CodecFamily,
): string | undefined {
  switch (family) {
    case 'nvenc':
    case 'av1nvenc':
      return 'cuda';
    case 'qsv':
      return 'qsv';
    case 'vaapi':
    case 'vaapi_wide':
      return 'vaapi';
    case 'videotoolbox':
      return 'videotoolbox';
    case 'amf':
    case 'av1amf':
      return 'd3d11va';
    case 'vulkan':
    case 'av1vulkan':
      return 'vulkan';
    default:
      return undefined;
  }
}

export function isCodecCompatibleWithHwaccel(
  codec: string | undefined,
  hwaccel: string | undefined,
): boolean {
  const required = getRequiredHwaccelForFamily(getCodecFamily(codec));
  if (!required) return true;
  const hw = normalizeHwaccel(hwaccel);
  return required === 'd3d11va'
    ? hw === 'd3d11va' || hw === 'amf'
    : hw === required;
}

export function getPresetsForCodecFamily(family: CodecFamily): PresetOption[] {
  switch (family) {
    case 'software':
      return SOFTWARE_PRESETS;
    case 'svtav1':
      return SVTAV1_PRESETS;
    case 'nvenc':
    case 'av1nvenc':
      return [...P_PRESETS, ...COMMON_NVENC_PRESETS];
    case 'qsv':
      return QSV_PRESETS;
    case 'amf':
      return AMF_PRESETS;
    case 'av1amf':
      return AV1_AMF_PRESETS;
    default:
      return [];
  }
}

export function getDefaultPresetForCodecFamily(
  family: CodecFamily,
): string | undefined {
  switch (family) {
    case 'software':
    case 'qsv':
      return 'medium';
    case 'nvenc':
    case 'av1nvenc':
      return 'p4';
    case 'amf':
    case 'av1amf':
      return 'balanced';
    case 'svtav1':
      return '6';
    default:
      return undefined;
  }
}

export interface QualityControlSpec {
  label: MessageDescriptor;
  shortTag: string;
  min: number;
  max: number;
  defaultValue: number;
  higherIsBetter: boolean;
  description: MessageDescriptor;
}

const LOWER_IS_BETTER = msg`Lower value = Higher Quality`;

function lowerBetterSpec(
  label: MessageDescriptor,
  shortTag: string,
  min: number,
  max: number,
  defaultValue: number,
): QualityControlSpec {
  return {
    label,
    shortTag,
    min,
    max,
    defaultValue,
    higherIsBetter: false,
    description: LOWER_IS_BETTER,
  };
}

export function getQualityControlSpec(
  codec: string | undefined,
): QualityControlSpec {
  const family = getCodecFamily(codec);
  const lower = codec?.trim().toLowerCase() ?? '';
  switch (family) {
    case 'nvenc':
      return lowerBetterSpec(msg`CQ (Constant Quality)`, 'CQ', 0, 51, 23);
    case 'av1nvenc':
      return lowerBetterSpec(msg`CQ (Constant Quality)`, 'CQ', 0, 63, 26);
    case 'qsv':
      return lowerBetterSpec(msg`Global Quality (ICQ)`, 'ICQ', 1, 51, 23);
    case 'vaapi':
      return lowerBetterSpec(msg`QP (Constant Quality)`, 'QP', 0, 51, 23);
    case 'vaapi_wide':
      return lowerBetterSpec(msg`Global Quality (CQP)`, 'QP', 1, 255, 30);
    case 'videotoolbox':
      return {
        label: msg`Quality (-q:v)`,
        shortTag: 'Q',
        min: 1,
        max: 100,
        defaultValue: 65,
        higherIsBetter: true,
        description: msg`Higher value = Higher Quality (on Intel Macs, set Target Bitrate instead)`,
      };
    case 'amf':
      return lowerBetterSpec(msg`QP (CQP Quality)`, 'QP', 0, 51, 23);
    case 'av1amf':
      return lowerBetterSpec(msg`QP (CQP Quality)`, 'QP', 0, 255, 100);
    case 'vulkan':
      return lowerBetterSpec(msg`QP (Constant Quality)`, 'QP', 0, 51, 23);
    case 'av1vulkan':
      return lowerBetterSpec(msg`QP (Constant Quality)`, 'QP', 0, 255, 100);
    case 'svtav1':
    case 'software_no_preset':
      return lowerBetterSpec(
        msg`CRF (Constant Rate Factor)`,
        'CRF',
        0,
        63,
        lower.includes('av1') ? 30 : 28,
      );
    default:
      return lowerBetterSpec(msg`CRF (Constant Rate Factor)`, 'CRF', 0, 51, 23);
  }
}

/**
 * Returns true when switching from `prev` to `next` changes the quality scale
 * direction or puts `currentValue` outside a sensible range for the new encoder.
 */
export function shouldResetQualityOnCodecChange(
  prev: QualityControlSpec,
  next: QualityControlSpec,
  currentValue: unknown,
): boolean {
  if (typeof currentValue !== 'number') return false;
  return (
    prev.higherIsBetter !== next.higherIsBetter ||
    (prev.max === 255) !== (next.max === 255) ||
    currentValue < next.min ||
    currentValue > next.max
  );
}

export function getHwaccelDevicePlaceholder(
  hwaccel: string | undefined,
  driDevices?: readonly string[],
): string | undefined {
  switch (normalizeHwaccel(hwaccel)) {
    case 'vaapi':
    case 'qsv':
      return driDevices?.[0] ?? '/dev/dri/renderD128';
    case 'cuda':
    case 'vulkan':
    case 'd3d11va':
    case 'amf':
      return '0';
    default:
      return undefined;
  }
}

const CANONICAL_FFMPEG_ENCODERS: Record<string, string> = {
  h264: 'libx264',
  h265: 'libx265',
  hevc: 'libx265',
  vp9: 'libvpx-vp9',
  av1: 'libaom-av1',
  svtav1: 'libsvtav1',
  h264nvenc: 'h264_nvenc',
  hevcnvenc: 'hevc_nvenc',
  h265nvenc: 'hevc_nvenc',
  h265_nvenc: 'hevc_nvenc',
  av1nvenc: 'av1_nvenc',
};

/** Map form codec aliases (`h264`, `h264nvenc`, etc.) to canonical FFmpeg encoder names. */
export function toCanonicalFfmpegEncoder(codec: string): string {
  const lower = codec.trim().toLowerCase();
  return CANONICAL_FFMPEG_ENCODERS[lower] ?? lower;
}

/**
 * Whether `hwaccel` has at least one verified working encoder on the host.
 * Returns `undefined` when capabilities are unavailable or `hwaccel` is CPU (`none`).
 */
export function isHwaccelAvailable(
  hwaccel: string | undefined,
  capabilities: FfmpegCapabilities | undefined,
): boolean | undefined {
  if (!capabilities?.available) return undefined;
  const key = normalizeHwaccel(hwaccel);
  if (key === 'none') return undefined;
  const canonical = key === 'amf' ? 'd3d11va' : key;
  return capabilities.hardware_accelerators.includes(canonical);
}

/**
 * Whether `codec` was detected as available on the host.
 * Returns `undefined` for stream copy, custom encoders, or when probe data is absent.
 */
export function isCodecAvailable(
  codec: string | undefined,
  capabilities: FfmpegCapabilities | undefined,
): boolean | undefined {
  if (!capabilities?.available) return undefined;
  const trimmed = codec?.trim();
  if (!trimmed) return undefined;
  const family = getCodecFamily(trimmed);
  if (family === 'copy' || family === 'custom') return undefined;
  const canonical = toCanonicalFfmpegEncoder(trimmed);
  if (
    family === 'software' ||
    family === 'software_no_preset' ||
    family === 'svtav1'
  ) {
    return capabilities.software_encoders.includes(canonical);
  }
  return capabilities.hardware_encoders.includes(canonical);
}

export function isKnownCodecOption(
  codec: string | undefined,
  hwaccel: string | undefined,
  mode: VideoEncodingMode,
): boolean {
  if (!codec) return true;
  if (mode === 'remux' && codec === 'copy') return true;
  if (getSoftwareCodecs(mode).some((opt) => opt.value === codec)) return true;
  return getHardwareCodecsForHwaccel(hwaccel, mode).some(
    (opt) => opt.value === codec,
  );
}

/**
 * Normalize legacy `h265`/`hevc` or `*_nvenc` aliases into the form's canonical
 * select option value when appropriate.
 */
export function normalizeFormCodecValue(
  codec: string | undefined,
  mode: VideoEncodingMode,
): string {
  const trimmed = codec?.trim() ?? '';
  if (!trimmed) return mode === 'remux' ? 'copy' : 'libx264';
  const lower = trimmed.toLowerCase();
  if (mode === 'remux') {
    if (lower === 'hevc') return 'h265';
    if (lower === 'h264_nvenc') return 'h264nvenc';
    if (
      lower === 'hevc_nvenc' ||
      lower === 'h265_nvenc' ||
      lower === 'h265nvenc'
    ) {
      return 'hevcnvenc';
    }
    if (lower === 'av1_nvenc') return 'av1nvenc';
  } else {
    if (lower === 'h264') return 'libx264';
    if (lower === 'h265' || lower === 'hevc') return 'libx265';
    if (lower === 'h264nvenc') return 'h264_nvenc';
    if (
      lower === 'hevcnvenc' ||
      lower === 'h265nvenc' ||
      lower === 'h265_nvenc'
    ) {
      return 'hevc_nvenc';
    }
    if (lower === 'av1nvenc') return 'av1_nvenc';
  }
  return trimmed;
}
