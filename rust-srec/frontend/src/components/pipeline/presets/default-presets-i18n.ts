import { msg } from '@lingui/core/macro';
import type { I18n, MessageDescriptor } from '@lingui/core';

export const DEFAULT_JOB_PRESET_NAMES: Record<string, MessageDescriptor> = {
  'preset-default-remux': msg`Remux`,
  'preset-default-remux-mkv': msg`Remux to MKV`,
  'preset-default-merge': msg`Merge Parts`,
  'preset-default-compress-fast': msg`Fast Compression`,
  'preset-default-compress-hq': msg`High Quality Compression`,
  'preset-default-thumbnail': msg`Thumbnail`,
  'preset-default-thumbnail-hd': msg`HD Thumbnail`,
  'preset-default-thumbnail-fullhd': msg`Full HD Thumbnail`,
  'preset-default-thumbnail-max': msg`Max Quality Thumbnail`,
  'preset-default-thumbnail-native': msg`Native Resolution Thumbnail`,
  'preset-default-audio-mp3': msg`Extract MP3`,
  'preset-default-audio-aac': msg`Extract AAC`,
  'preset-default-archive-zip': msg`ZIP Archive`,
  'preset-default-delete': msg`Delete Source`,
  'preset-default-copy': msg`Copy File`,
  'preset-default-move': msg`Move File`,
  'preset-default-upload': msg`Upload (Rclone)`,
  'preset-default-upload-rship': msg`Upload (Rship)`,
  'preset-default-upload-baidupcs': msg`Upload (Baidu Netdisk)`,
  'preset-default-upload-aliyunpan': msg`Upload (Aliyun Drive)`,
  'preset-default-upload-clouddrive2': msg`Upload (CloudDrive2)`,
  'preset-default-upload-delete': msg`Upload and Delete`,
  'preset-default-metadata': msg`Add Metadata`,
  'preset-default-custom-ffmpeg': msg`Custom FFmpeg`,
  'preset-default-execute': msg`Execute Command`,
  'preset-remux-faststart': msg`Remux with Faststart`,
  'preset-compress-archive': msg`Archive Compression`,
  'preset-audio-mp3-hq': msg`High Quality MP3`,
  'preset-thumbnail-preview': msg`Preview Thumbnail`,
  'preset-compress-hevc-max': msg`Max HEVC Compression`,
  'preset-compress-ultrafast': msg`Ultrafast Compression`,
  'preset-remux-clean': msg`Remux and Clean`,
  'preset-default-danmu-to-ass': msg`Chat to ASS Subtitles`,
  'preset-danmu-bilibili-web': msg`Chat Subtitles (Bilibili Web Style)`,
  'preset-danmu-half-screen': msg`Chat Subtitles (Half-Screen Subtitle Safe)`,
  'preset-danmu-live-archive': msg`Chat Subtitles (Live Stream Full Archive)`,
  'preset-default-ass-burnin': msg`ASS Subtitle Burn-in`,
  'preset-burnin-nvenc-h264': msg`ASS Burn-in (NVENC H.264)`,
  'preset-burnin-qsv-h264': msg`ASS Burn-in (QSV H.264)`,
  'preset-burnin-vaapi-h264': msg`ASS Burn-in (VA-API H.264)`,
  'preset-burnin-vt-h264': msg`ASS Burn-in (VideoToolbox H.264)`,
  'preset-burnin-amf-h264': msg`ASS Burn-in (AMF H.264)`,
  'preset-nvenc-h264-fast': msg`NVENC H.264 Fast`,
  'preset-nvenc-h264-hq': msg`NVENC H.264 High Quality`,
  'preset-nvenc-hevc-fast': msg`NVENC HEVC Fast`,
  'preset-nvenc-hevc-hq': msg`NVENC HEVC High Quality`,
  'preset-nvenc-h264-ll': msg`NVENC H.264 Low Latency`,
  'preset-nvenc-av1-fast': msg`NVENC AV1 Fast`,
  'preset-nvenc-av1-hq': msg`NVENC AV1 High Quality`,
  'preset-qsv-h264-fast': msg`QSV H.264 Fast`,
  'preset-qsv-hevc-hq': msg`QSV HEVC High Quality`,
  'preset-vaapi-h264': msg`VA-API H.264`,
  'preset-vaapi-hevc': msg`VA-API HEVC`,
  'preset-vt-h264': msg`VideoToolbox H.264`,
  'preset-vt-hevc': msg`VideoToolbox HEVC`,
  'preset-amf-h264': msg`AMF H.264`,
  'preset-amf-hevc': msg`AMF HEVC`,
};

export const PRESET_CATEGORY_NAMES: Record<string, MessageDescriptor> = {
  remux: msg`Remux`,
  compression: msg`Compression`,
  thumbnail: msg`Thumbnail`,
  audio: msg`Audio`,
  archive: msg`Archive`,
  upload: msg`Upload`,
  cleanup: msg`Cleanup`,
  file_ops: msg`File Operations`,
  custom: msg`Custom`,
  metadata: msg`Metadata`,
  danmu: msg`Chat`,
  subtitle: msg`Subtitle`,
};

export const DEFAULT_JOB_PRESET_DESCRIPTIONS: Record<
  string,
  MessageDescriptor
> = {
  'preset-default-remux': msg`Remux to MP4 without re-encoding. Fast and lossless - just changes the container format.`,
  'preset-default-remux-mkv': msg`Remux to MKV without re-encoding. Matroska supports more codecs and features.`,
  'preset-default-merge': msg`Concatenate multiple same-codec recording parts into a single video without re-encoding.`,
  'preset-default-compress-fast': msg`Fast H.264 compression (CRF 23). Good balance of speed, quality, and file size.`,
  'preset-default-compress-hq': msg`High quality H.265/HEVC compression (CRF 22). Smaller files but slower encoding.`,
  'preset-default-thumbnail': msg`Generate a thumbnail image from the video at 10 seconds (320px width).`,
  'preset-default-thumbnail-hd': msg`Generate a high-resolution thumbnail (640px width) at 10 seconds.`,
  'preset-default-thumbnail-fullhd': msg`Generate a Full HD thumbnail (1280px width) for modern displays and video players.`,
  'preset-default-thumbnail-max': msg`Generate a maximum quality thumbnail (1920px width) preserving full 1080p detail.`,
  'preset-default-thumbnail-native': msg`Generate a thumbnail at native stream resolution (no scaling). Best quality, largest file size.`,
  'preset-default-audio-mp3': msg`Extract audio track to MP3 format (192kbps). Good for podcasts and music.`,
  'preset-default-audio-aac': msg`Extract audio track to AAC format (256kbps). High quality, widely compatible.`,
  'preset-default-archive-zip': msg`Create a ZIP archive of the file. Good for bundling with metadata.`,
  'preset-default-delete': msg`Deletes the files produced by the previous step. Safe after an Upload step. After a transcode/remux it deletes the converted result, not the original — use "Remove Input on Success" on the transcode step to delete the source instead.`,
  'preset-default-copy': msg`Copy the file to another location. Keeps the original file.`,
  'preset-default-move': msg`Move the file to another location. Removes the original file.`,
  'preset-default-upload': msg`Upload file to cloud storage using rclone. Configure remote in rclone config.`,
  'preset-default-upload-rship': msg`Upload files to cloud storage using rship. Configure the remote and destination before use.`,
  'preset-default-upload-baidupcs': msg`Upload files to Baidu Netdisk using BaiduPCS-Go. Configure the account and destination before use.`,
  'preset-default-upload-aliyunpan': msg`Upload files to Aliyun Drive using aliyunpan. Sign in and configure the destination before use.`,
  'preset-default-upload-clouddrive2': msg`Upload files to a drive mounted in CloudDrive2. Connect CloudDrive2 and set the destination before use.`,
  'preset-default-upload-delete': msg`Upload file to cloud storage and delete local copy after successful upload.`,
  'preset-default-metadata': msg`Add metadata tags (title, artist, date) to the video file.`,
  'preset-default-custom-ffmpeg': msg`Run a custom FFmpeg command. Edit the args to customize.`,
  'preset-default-execute': msg`Run a custom shell command with placeholders (e.g. {input}, {inputs_json}, {streamer}, %Y%m%d).`,
  'preset-remux-faststart': msg`Remux to MP4 with faststart flag for web streaming optimization.`,
  'preset-compress-archive': msg`H.264 medium compression (CRF 23) optimized for long-term storage.`,
  'preset-audio-mp3-hq': msg`Extract audio to high-quality MP3 (320kbps) for podcast distribution.`,
  'preset-thumbnail-preview': msg`Generate a thumbnail at 30 seconds with 480px width for previews.`,
  'preset-compress-hevc-max': msg`Maximum HEVC/H.265 compression (CRF 28) for minimal file size.`,
  'preset-compress-ultrafast': msg`Ultrafast H.264 encoding (CRF 26) for quick sharing.`,
  'preset-remux-clean': msg`Remux to MP4 without re-encoding and delete the original file on success. Saves disk space.`,
  'preset-default-danmu-to-ass': msg`Convert chat XML (Bilibili-style) into .ass subtitles using DanmakuFactory. Pairs per segment and is batch-safe.`,
  'preset-danmu-bilibili-web': msg`Bold outlined chat matching Bilibili's web player (SimHei 38px, 80% opacity, 75% screen, no overlap, deduplicate repeats).`,
  'preset-danmu-half-screen': msg`Keep chat in the top 50% of the screen and block bottom subtitles so lower-third captions stay clear.`,
  'preset-danmu-live-archive': msg`Full-screen chat with SuperChat, gift, and membership cards rendered in the message box.`,
  'preset-default-ass-burnin': msg`Burn .ass subtitles into videos (produces *_burnin.mp4 by default). Pairs per segment and is batch-safe.`,
  'preset-burnin-nvenc-h264': msg`GPU-accelerated ASS subtitle burn-in using NVIDIA NVENC H.264 (CQ 23).`,
  'preset-burnin-qsv-h264': msg`GPU-accelerated ASS subtitle burn-in using Intel Quick Sync Video H.264 (ICQ 23).`,
  'preset-burnin-vaapi-h264': msg`GPU-accelerated ASS subtitle burn-in using Linux VA-API H.264 (QP 23). Works on Intel and AMD GPUs.`,
  'preset-burnin-vt-h264': msg`Hardware-accelerated ASS subtitle burn-in using Apple VideoToolbox H.264 (quality 65). On Intel Macs, set a target video bitrate instead.`,
  'preset-burnin-amf-h264': msg`GPU-accelerated ASS subtitle burn-in using AMD AMF H.264 (QP 23).`,
  'preset-nvenc-h264-fast': msg`Fast GPU-accelerated H.264 encoding using NVIDIA NVENC (CQ 23). Great speed-to-quality ratio.`,
  'preset-nvenc-h264-hq': msg`High quality GPU-accelerated H.264 encoding using NVIDIA NVENC (CQ 20). Best NVENC quality.`,
  'preset-nvenc-hevc-fast': msg`Fast GPU-accelerated HEVC/H.265 encoding using NVIDIA NVENC (CQ 24). Smaller files than H.264.`,
  'preset-nvenc-hevc-hq': msg`High quality GPU-accelerated HEVC/H.265 encoding using NVIDIA NVENC (CQ 21). Best compression ratio with GPU.`,
  'preset-nvenc-h264-ll': msg`Low-latency GPU-accelerated H.264 encoding for real-time applications. Minimal encoding delay.`,
  'preset-nvenc-av1-fast': msg`Fast GPU-accelerated AV1 encoding using NVIDIA NVENC (CQ 28). Requires RTX 4000+ series.`,
  'preset-nvenc-av1-hq': msg`High quality GPU-accelerated AV1 encoding using NVIDIA NVENC (CQ 24). Best compression ratio, requires RTX 4000+.`,
  'preset-qsv-h264-fast': msg`Fast GPU-accelerated H.264 encoding using Intel Quick Sync Video (ICQ 23).`,
  'preset-qsv-hevc-hq': msg`High quality GPU-accelerated HEVC/H.265 encoding using Intel Quick Sync Video (ICQ 22).`,
  'preset-vaapi-h264': msg`GPU-accelerated H.264 encoding using Linux VA-API (QP 23). Works on Intel and AMD GPUs.`,
  'preset-vaapi-hevc': msg`GPU-accelerated HEVC/H.265 encoding using Linux VA-API (QP 24). Works on Intel and AMD GPUs.`,
  'preset-vt-h264': msg`Hardware-accelerated H.264 encoding using Apple VideoToolbox (quality 65). On Intel Macs, set a target video bitrate instead.`,
  'preset-vt-hevc': msg`Hardware-accelerated HEVC/H.265 encoding using Apple VideoToolbox (quality 65). On Intel Macs, set a target video bitrate instead.`,
  'preset-amf-h264': msg`GPU-accelerated H.264 encoding using AMD AMF (QP 23).`,
  'preset-amf-hevc': msg`GPU-accelerated HEVC/H.265 encoding using AMD AMF (QP 24).`,
};

const DEFAULT_PIPELINE_PRESET_NAMES: Record<string, MessageDescriptor> = {
  'pipeline-standard': msg`Standard`,
  'pipeline-archive': msg`Archive to Cloud`,
  'pipeline-hq-archive': msg`High Quality Archive`,
  'pipeline-podcast': msg`Podcast Extraction`,
  'pipeline-quick-share': msg`Quick Share`,
  'pipeline-space-saver': msg`Space Saver`,
  'pipeline-full': msg`Full Processing`,
  'pipeline-full-single-pass': msg`Full Processing (Single Pass)`,
  'pipeline-local-archive': msg`Local Archive`,
  'pipeline-multimedia-archive': msg`Multimedia Archive`,
  'pipeline-preview-gallery': msg`Preview Gallery`,
  'pipeline-dual-format': msg`Dual Format`,
  'pipeline-stream-archive': msg`Stream Archive`,
  'pipeline-nvenc-standard': msg`GPU Standard`,
  'pipeline-nvenc-hq-archive': msg`GPU HQ Archive`,
  'pipeline-recipe-remux-mp4': msg`Remux to MP4`,
  'pipeline-recipe-remux-clean': msg`Remux and Clean`,
  'pipeline-recipe-burn-chat': msg`Burn Chat into Video`,
  'pipeline-recipe-burn-chat-clean': msg`Burn Chat and Clean Up`,
  'pipeline-recipe-merge-mp4': msg`Merge Parts`,
  'pipeline-recipe-cloud-cleanup': msg`Upload and Clean Up`,
};

const DEFAULT_PIPELINE_PRESET_DESCRIPTIONS: Record<string, MessageDescriptor> =
  {
    'pipeline-standard': msg`Basic post-processing: Remux FLV to MP4 and generate a thumbnail preview.`,
    'pipeline-archive': msg`Compress video for storage, upload to cloud, then delete local file to save space.`,
    'pipeline-hq-archive': msg`Maximum quality compression with HEVC, then upload to cloud storage.`,
    'pipeline-podcast': msg`Extract high-quality audio for podcast distribution and upload.`,
    'pipeline-quick-share': msg`Fast encoding for quick sharing on social media or messaging.`,
    'pipeline-space-saver': msg`Maximum compression to minimize storage usage, then delete original.`,
    'pipeline-full': msg`Complete workflow: Remux, generate thumbnail, add metadata, and upload.`,
    'pipeline-full-single-pass': msg`Remux to MP4 with recording title, streamer, and date, generate a thumbnail, and upload both without a separate metadata pass.`,
    'pipeline-local-archive': msg`Process locally: Remux to MP4, generate thumbnail, move to archive folder.`,
    'pipeline-multimedia-archive': msg`Full multimedia processing: Remux video, extract audio and thumbnail in parallel, then upload all.`,
    'pipeline-preview-gallery': msg`Generate multiple preview images at different timestamps for a gallery view.`,
    'pipeline-dual-format': msg`Process video and extract podcast audio in parallel, then upload both.`,
    'pipeline-stream-archive': msg`Default workflow: Remux to MP4 (deletes original), generate native-resolution thumbnail, upload both to cloud and delete local files.`,
    'pipeline-nvenc-standard': msg`GPU-accelerated post-processing: NVENC H.264 encoding and thumbnail generation.`,
    'pipeline-nvenc-hq-archive': msg`GPU-accelerated high quality archive: NVENC HEVC encoding, thumbnail, and cloud upload.`,
    'pipeline-recipe-remux-mp4': msg`Convert each recorded file to MP4 without re-encoding, keeping the original.`,
    'pipeline-recipe-remux-clean': msg`Convert each recorded file to MP4 without re-encoding and remove the original on success.`,
    'pipeline-recipe-burn-chat': msg`Convert chat XML to ASS subtitles and burn them into the paired video segment.`,
    'pipeline-recipe-burn-chat-clean': msg`Convert chat XML to ASS subtitles, burn them into the paired video segment and delete the subtitle files.`,
    'pipeline-recipe-merge-mp4': msg`Concatenate all recorded parts of a stream into one MP4 once the stream ends.`,
    'pipeline-recipe-cloud-cleanup': msg`Upload finished stream files to cloud storage via rclone and remove local copies after upload.`,
  };

const DEFAULT_RECIPE_NAMES: Record<string, MessageDescriptor> = {
  'recipe-just-mp4': msg`Just MP4`,
  'recipe-standard-mp4': msg`MP4 + Thumbnail`,
  'recipe-burn-chat': msg`Burn Chat into Video`,
  'recipe-merge-stream': msg`Merge into One MP4`,
  'recipe-cloud-backup': msg`Back Up to Cloud & Clean Up`,
  'recipe-save-space': msg`Save Space (H.265)`,
  'recipe-burn-and-cloud': msg`Burn Chat & Back Up to Cloud`,
};

const DEFAULT_RECIPE_DESCRIPTIONS: Record<string, MessageDescriptor> = {
  'recipe-just-mp4': msg`Convert each recorded part to MP4 without re-encoding and keep the original file.`,
  'recipe-standard-mp4': msg`Convert each recorded part to MP4 and generate a preview thumbnail.`,
  'recipe-burn-chat': msg`Turn recorded chat into subtitles and burn them directly onto each part.`,
  'recipe-merge-stream': msg`Join all recorded parts into a single MP4 once the stream finishes.`,
  'recipe-cloud-backup': msg`Convert each part to MP4, then upload finished files to cloud storage and free local disk after the stream ends.`,
  'recipe-save-space': msg`Re-encode each part to compact H.265 MP4 and remove the original file to save disk space.`,
  'recipe-burn-and-cloud': msg`Burn chat onto each part as it finishes, then upload to cloud storage and remove local copies when the stream ends.`,
};

export function isDefaultPreset(id: string): boolean {
  return (
    id in DEFAULT_JOB_PRESET_DESCRIPTIONS ||
    id in DEFAULT_PIPELINE_PRESET_DESCRIPTIONS ||
    id in DEFAULT_RECIPE_DESCRIPTIONS
  );
}

export function isDefaultRecipe(id: string): boolean {
  return id in DEFAULT_RECIPE_DESCRIPTIONS;
}

export function getRecipeName(
  recipe: { id: string; name: string },
  i18n: I18n,
): string {
  if (DEFAULT_RECIPE_NAMES[recipe.id]) {
    return i18n._(DEFAULT_RECIPE_NAMES[recipe.id]);
  }
  return recipe.name;
}

export function getRecipeDescription(
  recipe: { id: string; description?: string | null },
  i18n: I18n,
): string {
  if (DEFAULT_RECIPE_DESCRIPTIONS[recipe.id]) {
    return i18n._(DEFAULT_RECIPE_DESCRIPTIONS[recipe.id]);
  }
  return recipe.description || '';
}

/** Built-in job preset `name` -> canonical `id` map so name-only DAG step references still resolve localised labels. */
const DEFAULT_JOB_PRESET_ID_BY_NAME: Record<string, string> = {
  audio_mp3_hq: 'preset-audio-mp3-hq',
  compress_archive: 'preset-compress-archive',
  compress_hevc_max: 'preset-compress-hevc-max',
  compress_ultrafast: 'preset-compress-ultrafast',
  archive_zip: 'preset-default-archive-zip',
  ass_burnin: 'preset-default-ass-burnin',
  ass_burnin_amf_h264: 'preset-burnin-amf-h264',
  ass_burnin_nvenc_h264: 'preset-burnin-nvenc-h264',
  ass_burnin_qsv_h264: 'preset-burnin-qsv-h264',
  ass_burnin_vaapi_h264: 'preset-burnin-vaapi-h264',
  ass_burnin_vt_h264: 'preset-burnin-vt-h264',
  audio_aac: 'preset-default-audio-aac',
  audio_mp3: 'preset-default-audio-mp3',
  compress_fast: 'preset-default-compress-fast',
  compress_hq: 'preset-default-compress-hq',
  copy: 'preset-default-copy',
  custom_ffmpeg: 'preset-default-custom-ffmpeg',
  danmu_bilibili_web: 'preset-danmu-bilibili-web',
  danmu_half_screen: 'preset-danmu-half-screen',
  danmu_live_archive: 'preset-danmu-live-archive',
  danmu_to_ass: 'preset-default-danmu-to-ass',
  delete_source: 'preset-default-delete',
  execute: 'preset-default-execute',
  merge: 'preset-default-merge',
  add_metadata: 'preset-default-metadata',
  move: 'preset-default-move',
  remux: 'preset-default-remux',
  remux_mkv: 'preset-default-remux-mkv',
  thumbnail: 'preset-default-thumbnail',
  thumbnail_fullhd: 'preset-default-thumbnail-fullhd',
  thumbnail_hd: 'preset-default-thumbnail-hd',
  thumbnail_max: 'preset-default-thumbnail-max',
  thumbnail_native: 'preset-default-thumbnail-native',
  upload: 'preset-default-upload',
  baidupcs_upload: 'preset-default-upload-baidupcs',
  aliyunpan_upload: 'preset-default-upload-aliyunpan',
  clouddrive2_upload: 'preset-default-upload-clouddrive2',
  upload_and_delete: 'preset-default-upload-delete',
  rship_upload: 'preset-default-upload-rship',
  nvenc_av1_fast: 'preset-nvenc-av1-fast',
  nvenc_av1_hq: 'preset-nvenc-av1-hq',
  nvenc_h264_fast: 'preset-nvenc-h264-fast',
  nvenc_h264_hq: 'preset-nvenc-h264-hq',
  nvenc_h264_lowlatency: 'preset-nvenc-h264-ll',
  nvenc_hevc_fast: 'preset-nvenc-hevc-fast',
  nvenc_hevc_hq: 'preset-nvenc-hevc-hq',
  qsv_h264_fast: 'preset-qsv-h264-fast',
  qsv_hevc_hq: 'preset-qsv-hevc-hq',
  vaapi_h264: 'preset-vaapi-h264',
  vaapi_hevc: 'preset-vaapi-hevc',
  videotoolbox_h264: 'preset-vt-h264',
  videotoolbox_hevc: 'preset-vt-hevc',
  amf_h264: 'preset-amf-h264',
  amf_hevc: 'preset-amf-hevc',
  remux_clean: 'preset-remux-clean',
  remux_faststart: 'preset-remux-faststart',
  thumbnail_preview: 'preset-thumbnail-preview',
};

/** Built-in workflow `name` -> canonical `id` map for name-only workflow step references. */
const DEFAULT_PIPELINE_PRESET_ID_BY_NAME: Record<string, string> = {
  'Archive to Cloud': 'pipeline-archive',
  'Dual Format': 'pipeline-dual-format',
  'Full Processing': 'pipeline-full',
  'Full Processing (Single Pass)': 'pipeline-full-single-pass',
  'High Quality Archive': 'pipeline-hq-archive',
  'Local Archive': 'pipeline-local-archive',
  'Multimedia Archive': 'pipeline-multimedia-archive',
  'GPU HQ Archive': 'pipeline-nvenc-hq-archive',
  'GPU Standard': 'pipeline-nvenc-standard',
  'Podcast Extraction': 'pipeline-podcast',
  'Preview Gallery': 'pipeline-preview-gallery',
  'Quick Share': 'pipeline-quick-share',
  'Burn Chat into Video': 'pipeline-recipe-burn-chat',
  'Burn Chat and Clean Up': 'pipeline-recipe-burn-chat-clean',
  'Upload and Clean Up': 'pipeline-recipe-cloud-cleanup',
  'Merge Parts': 'pipeline-recipe-merge-mp4',
  'Remux and Clean': 'pipeline-recipe-remux-clean',
  'Remux to MP4': 'pipeline-recipe-remux-mp4',
  'Space Saver': 'pipeline-space-saver',
  Standard: 'pipeline-standard',
  'Stream Archive': 'pipeline-stream-archive',
};

/**
 * Get the translated name for a job preset.
 * @param preset
 * @param i18n
 */
export function getJobPresetName(
  preset: { id: string; name: string },
  i18n: I18n,
): string {
  const canonicalId = DEFAULT_JOB_PRESET_NAMES[preset.id]
    ? preset.id
    : DEFAULT_JOB_PRESET_ID_BY_NAME[preset.name];
  if (canonicalId && DEFAULT_JOB_PRESET_NAMES[canonicalId]) {
    return i18n._(DEFAULT_JOB_PRESET_NAMES[canonicalId]);
  }
  return preset.name;
}

/**
 * Get the translated description for a job preset.
 * @param preset
 * @param i18n
 */
export function getJobPresetDescription(
  preset: { id: string; description?: string | null },
  i18n: I18n,
): string {
  if (DEFAULT_JOB_PRESET_DESCRIPTIONS[preset.id]) {
    return i18n._(DEFAULT_JOB_PRESET_DESCRIPTIONS[preset.id]);
  }
  return preset.description || '';
}

/**
 * Get the translated name for a pipeline preset (workflow).
 * @param workflow
 * @param i18n
 */
export function getPipelinePresetName(
  workflow: { id: string; name: string },
  i18n: I18n,
): string {
  const canonicalId = DEFAULT_PIPELINE_PRESET_NAMES[workflow.id]
    ? workflow.id
    : DEFAULT_PIPELINE_PRESET_ID_BY_NAME[workflow.name];
  if (canonicalId && DEFAULT_PIPELINE_PRESET_NAMES[canonicalId]) {
    return i18n._(DEFAULT_PIPELINE_PRESET_NAMES[canonicalId]);
  }
  return workflow.name;
}

/**
 * Get the translated description for a pipeline preset (workflow).
 * @param workflow
 * @param i18n
 */
export function getPipelinePresetDescription(
  workflow: { id: string; description?: string | null },
  i18n: I18n,
): string {
  if (DEFAULT_PIPELINE_PRESET_DESCRIPTIONS[workflow.id]) {
    return i18n._(DEFAULT_PIPELINE_PRESET_DESCRIPTIONS[workflow.id]);
  }
  return workflow.description || '';
}

/**
 * Get the translated name for a preset category.
 * @param category
 * @param i18n
 */
export function getCategoryName(category: string, i18n: I18n): string {
  if (PRESET_CATEGORY_NAMES[category]) {
    return i18n._(PRESET_CATEGORY_NAMES[category]);
  }
  return category;
}
