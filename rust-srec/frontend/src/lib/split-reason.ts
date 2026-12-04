import type { I18n, MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type React from 'react';
import { createElement as h } from 'react';

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0;
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function formatSignature(value: unknown): string | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  const unsigned = value >>> 0;
  return `0x${unsigned.toString(16).padStart(8, '0')}`;
}

function formatWxH(width: unknown, height: unknown): string | null {
  if (typeof width !== 'number' || typeof height !== 'number') return null;
  if (!Number.isFinite(width) || !Number.isFinite(height)) return null;
  return `${width}×${height}`;
}

function formatHz(value: unknown): string | null {
  if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0)
    return null;
  if (value >= 1000) {
    const khz = value / 1000;
    const pretty = Number.isInteger(khz) ? khz.toFixed(0) : khz.toFixed(1);
    return `${pretty}kHz`;
  }
  return `${value}Hz`;
}

function formatResolutionSide(details: unknown): string | null {
  if (!isObject(details)) return null;
  return formatWxH(details.width, details.height);
}

function formatSplitReasonFromCode(i18n: I18n, code: string): string | null {
  switch (code) {
    case 'manual':
      return i18n._(msg`Manual cut`);
    case 'size_limit':
      return i18n._(msg`Size limit`);
    case 'duration_limit':
      return i18n._(msg`Duration limit`);
    case 'header_received':
      return i18n._(msg`Header received`);
    case 'discontinuity':
      return i18n._(msg`Discontinuity`);
    case 'stream_structure_change':
      return i18n._(msg`Stream structure change`);
    case 'resolution_change':
      return i18n._(msg`Resolution change`);
    case 'video_codec_change':
      return i18n._(msg`Video codec change`);
    case 'audio_codec_change':
      return i18n._(msg`Audio codec change`);
    case 'title_change':
      return i18n._(msg`Title change`);
    default:
      return code;
  }
}

export function formatSplitReason(i18n: I18n, reason: unknown): string | null {
  if (isObject(reason)) {
    const code = reason.code;
    if (isNonEmptyString(code)) {
      return formatSplitReasonFromCode(i18n, code.trim());
    }
    return null;
  }
  return null;
}

type Row = { label: MessageDescriptor; from: string; to: string };

function monoCell(text: string): React.ReactElement {
  return h(
    'span',
    { className: 'font-mono text-[11px] text-foreground' },
    text,
  );
}

function labelCell(text: string): React.ReactElement {
  return h(
    'span',
    { className: 'text-[11px] text-muted-foreground pr-3 whitespace-nowrap' },
    text,
  );
}

function ComparisonTable({
  i18n,
  rows,
}: {
  i18n: I18n;
  rows: Row[];
}): React.ReactElement {
  return h(
    'table',
    { className: 'mt-1 w-full border-collapse' },
    h(
      'thead',
      null,
      h(
        'tr',
        null,
        h('th', { className: 'w-[30%]' }),
        h(
          'th',
          {
            className:
              'text-[10px] font-medium text-muted-foreground pb-1 pr-3 text-left',
          },
          i18n._(msg({ message: 'From', context: 'Comparison table column' })),
        ),
        h(
          'th',
          {
            className:
              'text-[10px] font-medium text-muted-foreground pb-1 text-left',
          },
          i18n._(msg({ message: 'To', context: 'Comparison table column' })),
        ),
      ),
    ),
    h(
      'tbody',
      null,
      ...rows.map((row, i) =>
        h(
          'tr',
          { key: i, className: 'border-t border-border/30' },
          h('td', { className: 'py-0.5' }, labelCell(i18n._(row.label))),
          h('td', { className: 'py-0.5 pr-3' }, monoCell(row.from)),
          h('td', { className: 'py-0.5' }, monoCell(row.to)),
        ),
      ),
    ),
  );
}

function videoCodecRows(details: Record<string, unknown>): Row[] {
  const from = isObject(details.from) ? details.from : {};
  const to = isObject(details.to) ? details.to : {};
  const rows: Row[] = [];

  rows.push({
    label: msg`Codec`,
    from: isNonEmptyString(from.codec) ? from.codec : '—',
    to: isNonEmptyString(to.codec) ? to.codec : '—',
  });

  const fProfile =
    typeof from.profile === 'number' && Number.isFinite(from.profile)
      ? String(from.profile)
      : null;
  const tProfile =
    typeof to.profile === 'number' && Number.isFinite(to.profile)
      ? String(to.profile)
      : null;
  if (fProfile || tProfile) {
    rows.push({
      label: msg`Profile`,
      from: fProfile ?? '—',
      to: tProfile ?? '—',
    });
  }

  const fLevel =
    typeof from.level === 'number' && Number.isFinite(from.level)
      ? String(from.level)
      : null;
  const tLevel =
    typeof to.level === 'number' && Number.isFinite(to.level)
      ? String(to.level)
      : null;
  if (fLevel || tLevel) {
    rows.push({ label: msg`Level`, from: fLevel ?? '—', to: tLevel ?? '—' });
  }

  const fRes = formatWxH(from.width, from.height);
  const tRes = formatWxH(to.width, to.height);
  if (fRes || tRes) {
    rows.push({ label: msg`Resolution`, from: fRes ?? '—', to: tRes ?? '—' });
  }

  const fSig = formatSignature(from.signature);
  const tSig = formatSignature(to.signature);
  if (fSig || tSig) {
    rows.push({ label: msg`Signature`, from: fSig ?? '—', to: tSig ?? '—' });
  }

  return rows;
}

function audioCodecRows(details: Record<string, unknown>): Row[] {
  const from = isObject(details.from) ? details.from : {};
  const to = isObject(details.to) ? details.to : {};
  const rows: Row[] = [];

  rows.push({
    label: msg`Codec`,
    from: isNonEmptyString(from.codec) ? from.codec : '—',
    to: isNonEmptyString(to.codec) ? to.codec : '—',
  });

  const fHz = formatHz(from.sample_rate);
  const tHz = formatHz(to.sample_rate);
  if (fHz || tHz) {
    rows.push({ label: msg`Sample Rate`, from: fHz ?? '—', to: tHz ?? '—' });
  }

  const fCh =
    typeof from.channels === 'number' &&
    Number.isFinite(from.channels) &&
    from.channels > 0
      ? `${from.channels}ch`
      : null;
  const tCh =
    typeof to.channels === 'number' &&
    Number.isFinite(to.channels) &&
    to.channels > 0
      ? `${to.channels}ch`
      : null;
  if (fCh || tCh) {
    rows.push({ label: msg`Channels`, from: fCh ?? '—', to: tCh ?? '—' });
  }

  const fSig = formatSignature(from.signature);
  const tSig = formatSignature(to.signature);
  if (fSig || tSig) {
    rows.push({ label: msg`Signature`, from: fSig ?? '—', to: tSig ?? '—' });
  }

  return rows;
}

export interface DiscontinuityDetailsView {
  timestampDeltaMs: number | null;
  timestampReset: boolean;
  formatChange: { code: string; details?: unknown } | null;
}

export function parseDiscontinuityDetails(
  details: unknown,
): DiscontinuityDetailsView | null {
  if (!isObject(details)) return null;
  const timestampReset = details.timestamp_reset === true;
  const timestampDeltaMs =
    typeof details.timestamp_delta_ms === 'number' &&
    Number.isFinite(details.timestamp_delta_ms)
      ? details.timestamp_delta_ms
      : null;
  let formatChange: { code: string; details?: unknown } | null = null;
  if (
    isObject(details.format_change) &&
    isNonEmptyString(details.format_change.code)
  ) {
    formatChange = {
      code: details.format_change.code.trim(),
      details: details.format_change.details,
    };
  }
  if (!timestampReset && timestampDeltaMs === null && !formatChange) {
    return null;
  }
  return { timestampDeltaMs, timestampReset, formatChange };
}

function formatSignedDeltaMs(ms: number): string {
  const sign = ms >= 0 ? '+' : '-';
  const abs = Math.abs(ms);
  if (abs >= 1000) {
    return `${sign}${(abs / 1000).toFixed(1)}s`;
  }
  return `${sign}${Math.round(abs)}ms`;
}

export function SplitReasonDetails({
  i18n,
  code,
  details,
}: {
  i18n: I18n;
  code: string;
  details: unknown;
}): React.ReactElement | null {
  switch (code) {
    case 'video_codec_change': {
      if (!isObject(details)) return null;
      const rows = videoCodecRows(details);
      if (rows.length === 0) return null;
      return h(
        'div',
        {
          className:
            'mt-2 rounded-md border border-border/60 bg-muted/30 px-2 pb-1.5',
        },
        h(ComparisonTable, { i18n, rows }),
      );
    }
    case 'audio_codec_change': {
      if (!isObject(details)) return null;
      const rows = audioCodecRows(details);
      if (rows.length === 0) return null;
      return h(
        'div',
        {
          className:
            'mt-2 rounded-md border border-border/60 bg-muted/30 px-2 pb-1.5',
        },
        h(ComparisonTable, { i18n, rows }),
      );
    }
    case 'resolution_change': {
      if (!isObject(details)) return null;
      const from = formatResolutionSide(details.from);
      const to = formatResolutionSide(details.to);
      if (!from && !to) return null;
      return h(
        'div',
        {
          className:
            'mt-2 flex items-center gap-2 rounded-md border border-border/60 bg-muted/30 px-3 py-1.5 font-mono text-[11px]',
        },
        h('span', { className: 'text-foreground' }, from ?? '—'),
        h('span', { className: 'text-muted-foreground' }, '→'),
        h('span', { className: 'text-foreground' }, to ?? '—'),
      );
    }
    case 'stream_structure_change': {
      if (!isObject(details)) return null;
      const desc = details.description;
      if (!isNonEmptyString(desc)) return null;
      return h(
        'div',
        {
          className:
            'mt-2 rounded-md border border-border/60 bg-muted/30 px-3 py-1.5 text-[11px] text-muted-foreground break-words',
        },
        desc,
      );
    }
    case 'title_change': {
      if (!isObject(details)) return null;
      const from = isNonEmptyString(details.from) ? details.from : null;
      const to = isNonEmptyString(details.to) ? details.to : null;
      if (!from && !to) return null;
      return h(
        'div',
        {
          className:
            'mt-2 flex flex-wrap items-center gap-1.5 rounded-md border border-border/60 bg-muted/30 px-3 py-1.5 text-[11px] break-words',
        },
        h('span', { className: 'text-muted-foreground' }, from ?? '—'),
        h('span', { className: 'text-muted-foreground/70' }, '→'),
        h('span', { className: 'font-medium text-foreground' }, to ?? '—'),
      );
    }
    case 'discontinuity': {
      const parsed = parseDiscontinuityDetails(details);
      if (!parsed) return null;
      const children: React.ReactElement[] = [];

      if (parsed.timestampReset) {
        children.push(
          h(
            'div',
            {
              key: 'timing',
              className: 'text-[11px] text-muted-foreground',
            },
            i18n._(msg`Timestamp reset`),
          ),
        );
      } else if (parsed.timestampDeltaMs !== null) {
        children.push(
          h(
            'div',
            {
              key: 'timing',
              className:
                'flex items-center gap-1.5 text-[11px] text-muted-foreground',
            },
            h('span', null, i18n._(msg`Timestamp jump`)),
            h(
              'span',
              { className: 'font-mono text-foreground' },
              formatSignedDeltaMs(parsed.timestampDeltaMs),
            ),
          ),
        );
      }

      if (parsed.formatChange) {
        const changeLabel = formatSplitReasonFromCode(
          i18n,
          parsed.formatChange.code,
        );
        const nested = SplitReasonDetails({
          i18n,
          code: parsed.formatChange.code,
          details: parsed.formatChange.details,
        });
        children.push(
          h(
            'div',
            {
              key: 'format-change',
              className: children.length > 0 ? 'mt-1.5' : '',
            },
            changeLabel
              ? h(
                  'div',
                  { className: 'text-[11px] font-medium text-foreground' },
                  changeLabel,
                )
              : null,
            nested,
          ),
        );
      }

      if (children.length === 0) return null;
      return h('div', { className: 'mt-1.5' }, ...children);
    }
    default:
      return null;
  }
}
