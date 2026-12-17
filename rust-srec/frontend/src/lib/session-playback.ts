import type { SessionSegment } from '@/api/schemas/session';
import type { MediaOutput } from '@/api/schemas/system';
import { isPlayable } from '@/lib/media';

export interface PlaybackTarget {
  output: MediaOutput;
  seekSecs: number;
  relativeSessionSecs: number;
}

interface PlaybackSessionWindow {
  start_time: string;
  duration_secs?: number | null;
}

interface CandidateInterval {
  output: MediaOutput;
  startMs: number;
  endMs: number;
  durationSecs: number | null;
  fromSegment: boolean;
}

interface SegmentLookup {
  byFullPath: Map<string, SessionSegment>;
  byFullStem: Map<string, SessionSegment | null>;
  byFileName: Map<string, SessionSegment | null>;
  byFileStem: Map<string, SessionSegment | null>;
}

/** Slack around segment and recording boundaries so edge timestamps still match. */
const BOUNDARY_SLACK_MS = 5_000;

function positiveFinite(value: number | null | undefined): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value > 0
    ? value
    : null;
}

function parseTimestampMs(value: string | null | undefined): number | null {
  if (typeof value !== 'string' || value.trim().length === 0) return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function normalizeMediaPath(path: string): string {
  const normalized = path.replaceAll('\\', '/');
  const normalizedLower = normalized.toLowerCase();

  let stripped = normalized;
  if (normalizedLower.startsWith('//?/unc/')) {
    stripped = `//${normalized.slice('//?/UNC/'.length)}`;
  } else if (/^\/\/\?\/[a-z]:($|\/)/i.test(normalized)) {
    stripped = normalized.slice('//?/'.length);
  }

  if (/^[a-z]:($|\/)/.test(stripped)) {
    return `${stripped[0].toUpperCase()}${stripped.slice(1)}`;
  }

  return stripped;
}

function stripExtension(normalizedPath: string): string {
  const lastSlash = normalizedPath.lastIndexOf('/');
  const lastDot = normalizedPath.lastIndexOf('.');
  return lastDot > lastSlash + 1
    ? normalizedPath.slice(0, lastDot)
    : normalizedPath;
}

function extractFileName(normalizedPath: string): string {
  return normalizedPath.slice(normalizedPath.lastIndexOf('/') + 1);
}

function setUnique(
  map: Map<string, SessionSegment | null>,
  key: string,
  segment: SessionSegment,
): void {
  if (!key) return;
  const existing = map.get(key);
  if (existing === undefined) {
    map.set(key, segment);
  } else if (existing !== segment) {
    map.set(key, null);
  }
}

function buildSegmentLookup(
  segments: readonly SessionSegment[],
): SegmentLookup {
  const byFullPath = new Map<string, SessionSegment>();
  const byFullStem = new Map<string, SessionSegment | null>();
  const byFileName = new Map<string, SessionSegment | null>();
  const byFileStem = new Map<string, SessionSegment | null>();

  for (const segment of segments) {
    if (segment.file_path.trim().length === 0) continue;
    const normalizedPath = normalizeMediaPath(segment.file_path);
    const fullStem = stripExtension(normalizedPath);
    const fileName = extractFileName(normalizedPath);
    const fileStem = stripExtension(fileName);

    if (!byFullPath.has(normalizedPath)) {
      byFullPath.set(normalizedPath, segment);
    }
    setUnique(byFullStem, fullStem, segment);
    setUnique(byFileName, fileName, segment);
    setUnique(byFileStem, fileStem, segment);
  }

  return { byFullPath, byFullStem, byFileName, byFileStem };
}

function findMatchingSegment(
  output: MediaOutput,
  lookup: SegmentLookup,
): SessionSegment | undefined {
  if (output.file_path.trim().length === 0) return undefined;
  const normalizedPath = normalizeMediaPath(output.file_path);
  const fullStem = stripExtension(normalizedPath);
  const fileName = extractFileName(normalizedPath);
  const fileStem = stripExtension(fileName);

  return (
    lookup.byFullPath.get(normalizedPath) ??
    lookup.byFullStem.get(fullStem) ??
    lookup.byFileName.get(fileName) ??
    lookup.byFileStem.get(fileStem) ??
    undefined
  );
}

function buildSegmentInterval(
  output: MediaOutput,
  segment: SessionSegment,
): CandidateInterval | null {
  const startMs = parseTimestampMs(segment.created_at);
  const completedMs = parseTimestampMs(segment.completed_at);
  const segDurationSecs = positiveFinite(segment.duration_secs);
  const outDurationSecs = positiveFinite(output.duration_secs);
  const intervalDurationSecs = segDurationSecs ?? outDurationSecs;

  if (startMs !== null) {
    let endMs: number | null = null;
    if (completedMs !== null && completedMs > startMs) {
      endMs = completedMs;
    } else if (intervalDurationSecs !== null) {
      endMs = startMs + intervalDurationSecs * 1_000;
    }
    if (endMs === null) return null;

    return {
      output,
      startMs,
      endMs,
      durationSecs:
        outDurationSecs ??
        segDurationSecs ??
        positiveFinite((endMs - startMs) / 1_000),
      fromSegment: true,
    };
  }

  if (completedMs !== null && intervalDurationSecs !== null) {
    return {
      output,
      startMs: completedMs - intervalDurationSecs * 1_000,
      endMs: completedMs,
      durationSecs: outDurationSecs ?? segDurationSecs,
      fromSegment: true,
    };
  }

  return null;
}

function buildOutputFallbackInterval(
  output: MediaOutput,
): CandidateInterval | null {
  const endMs = parseTimestampMs(output.created_at);
  const durationSecs = positiveFinite(output.duration_secs);
  if (endMs === null || durationSecs === null) return null;

  return {
    output,
    startMs: endMs - durationSecs * 1_000,
    endMs,
    durationSecs,
    fromSegment: false,
  };
}

function formatPriority(format: string): number {
  const upper = format.toUpperCase();
  if (upper === 'VIDEO') return 0;
  if (upper === 'AUDIO') return 1;
  return 2;
}

function intervalDistanceMs(
  timestampMs: number,
  startMs: number,
  endMs: number,
): number {
  if (timestampMs < startMs) return startMs - timestampMs;
  if (timestampMs > endMs) return timestampMs - endMs;
  return 0;
}

function selectBestCandidate(
  timestampMs: number,
  candidates: readonly CandidateInterval[],
): CandidateInterval | null {
  let best: CandidateInterval | null = null;
  let bestDistance = Infinity;
  let bestFormat = Infinity;

  for (const candidate of candidates) {
    const distance = intervalDistanceMs(
      timestampMs,
      candidate.startMs,
      candidate.endMs,
    );
    if (distance > BOUNDARY_SLACK_MS) continue;

    const formatRank = formatPriority(candidate.output.format);
    const isBetter =
      best === null ||
      distance < bestDistance ||
      (distance === bestDistance &&
        (formatRank < bestFormat ||
          (formatRank === bestFormat &&
            candidate.fromSegment &&
            !best.fromSegment)));

    if (isBetter) {
      best = candidate;
      bestDistance = distance;
      bestFormat = formatRank;
    }
  }

  return best;
}

function earliestAnchorMs(
  sessionStartMs: number,
  segments: readonly SessionSegment[],
): number {
  let anchorMs = sessionStartMs;
  for (const segment of segments) {
    const segStartMs = parseTimestampMs(segment.created_at);
    if (segStartMs !== null && segStartMs < anchorMs) {
      anchorMs = segStartMs;
    }
  }
  return anchorMs;
}

function computeSeekSecs(
  timestampMs: number,
  startMs: number,
  leadInSecs: number,
  durationSecs: number | null,
): number {
  const rawSeekSecs = (timestampMs - startMs) / 1_000 - leadInSecs;
  if (durationSecs === null) {
    return Math.max(0, rawSeekSecs);
  }
  const maxSeekSecs = Math.max(0, durationSecs - 1);
  return Math.min(Math.max(0, rawSeekSecs), maxSeekSecs);
}

/**
 * Resolves a session wall-clock timestamp to the playable output covering that
 * moment and the seek offset inside that file.
 */
export function resolvePlaybackTarget(
  timestampMs: number,
  session: PlaybackSessionWindow,
  outputs: readonly MediaOutput[],
  segments: readonly SessionSegment[],
  leadInSecs = 10,
): PlaybackTarget | null {
  if (!Number.isFinite(timestampMs)) return null;
  const sessionStartMs = parseTimestampMs(session.start_time);
  if (sessionStartMs === null) return null;

  const playableOutputs = outputs.filter(isPlayable);
  if (playableOutputs.length === 0) return null;

  const effectiveLeadInSecs = Number.isFinite(leadInSecs)
    ? Math.max(0, leadInSecs)
    : 0;
  const relativeSessionSecs = Math.max(
    0,
    (timestampMs - sessionStartMs) / 1_000,
  );

  const segmentLookup = buildSegmentLookup(segments);
  const candidates: CandidateInterval[] = [];
  const unmatchedOutputs: MediaOutput[] = [];

  for (const output of playableOutputs) {
    const matchedSegment = findMatchingSegment(output, segmentLookup);
    const segmentInterval = matchedSegment
      ? buildSegmentInterval(output, matchedSegment)
      : null;
    if (segmentInterval) {
      candidates.push(segmentInterval);
    } else {
      unmatchedOutputs.push(output);
    }
  }

  // A single playable output with no matching segment (e.g. a concatenated
  // full-session MP4 created after post-processing, or a single recording with
  // no segment rows) anchors to the session start rather than
  // `output.created_at - duration_secs`, which shifts by post-processing delay.
  if (playableOutputs.length === 1 && unmatchedOutputs.length === 1) {
    const [onlyOutput] = unmatchedOutputs;
    const anchorMs = earliestAnchorMs(sessionStartMs, segments);
    const durationSecs =
      positiveFinite(onlyOutput.duration_secs) ??
      positiveFinite(session.duration_secs);

    if (timestampMs < anchorMs - BOUNDARY_SLACK_MS) return null;
    if (
      durationSecs !== null &&
      timestampMs > anchorMs + durationSecs * 1_000 + BOUNDARY_SLACK_MS
    ) {
      return null;
    }

    return {
      output: onlyOutput,
      seekSecs: computeSeekSecs(
        timestampMs,
        anchorMs,
        effectiveLeadInSecs,
        durationSecs,
      ),
      relativeSessionSecs,
    };
  }

  for (const output of unmatchedOutputs) {
    const fallbackInterval = buildOutputFallbackInterval(output);
    if (fallbackInterval) {
      candidates.push(fallbackInterval);
    }
  }

  const matched = selectBestCandidate(timestampMs, candidates);
  if (!matched) return null;

  return {
    output: matched.output,
    seekSecs: computeSeekSecs(
      timestampMs,
      matched.startMs,
      effectiveLeadInSecs,
      matched.durationSecs,
    ),
    relativeSessionSecs,
  };
}
