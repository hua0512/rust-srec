/** HEVC Main at level 4.1, which every browser that plays HEVC accepts. */
const HEVC_TYPE = 'video/mp4; codecs="hvc1.1.6.L123.B0"';

/**
 * Whether `codec` names HEVC. Platforms write it in their own ways, and
 * players as the RFC 6381 string of the track.
 */
export function isHevcCodec(codec: string | null | undefined): boolean {
  return /hevc|h\.?265|hvc1|hev1/i.test(codec ?? '');
}

let hevcSupported: boolean | undefined;

/** Whether this browser plays HEVC. The answer does not change while it runs. */
export function isHevcSupported(): boolean {
  if (typeof window === 'undefined') return true;
  if (hevcSupported === undefined) {
    // iPhones have only the managed variant.
    const mediaSource =
      window.MediaSource ??
      (window as { ManagedMediaSource?: typeof MediaSource })
        .ManagedMediaSource;
    hevcSupported = mediaSource
      ? mediaSource.isTypeSupported(HEVC_TYPE)
      : document.createElement('video').canPlayType(HEVC_TYPE) !== '';
  }
  return hevcSupported;
}
