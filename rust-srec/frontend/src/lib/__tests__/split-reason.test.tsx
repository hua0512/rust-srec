import { setupI18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { SplitReasonDetails } from '../split-reason';

// Descriptors built here carry the same generated ids as the ones inside
// `split-reason.ts`, so a catalog keyed by them proves the diff-table labels
// are resolved through `i18n` rather than hardcoded English.
const codec = msg`Codec`;
const sampleRate = msg`Sample Rate`;
const from = msg({ message: 'From', context: 'Comparison table column' });
const to = msg({ message: 'To', context: 'Comparison table column' });
const timestampJump = msg`Timestamp jump`;
const timestampReset = msg`Timestamp reset`;
const resolutionChange = msg`Resolution change`;

const i18n = setupI18n({
  locale: 'xx',
  messages: {
    xx: {
      [String(codec.id)]: 'CODEC',
      [String(sampleRate.id)]: 'SAMPLE RATE',
      [String(from.id)]: 'BEFORE',
      [String(to.id)]: 'AFTER',
      [String(timestampJump.id)]: 'TIMESTAMP JUMP',
      [String(timestampReset.id)]: 'TIMESTAMP RESET',
      [String(resolutionChange.id)]: 'RESOLUTION CHANGE',
    },
  },
});

describe('SplitReasonDetails', () => {
  it('translates the video codec diff table', () => {
    render(
      <SplitReasonDetails
        i18n={i18n}
        code="video_codec_change"
        details={{ from: { codec: 'h264' }, to: { codec: 'hevc' } }}
      />,
    );

    expect(screen.getByText('BEFORE')).toBeInTheDocument();
    expect(screen.getByText('AFTER')).toBeInTheDocument();
    expect(screen.getByText('CODEC')).toBeInTheDocument();
    expect(screen.getByText('h264')).toBeInTheDocument();
    expect(screen.getByText('hevc')).toBeInTheDocument();
  });

  it('translates the audio codec diff table', () => {
    render(
      <SplitReasonDetails
        i18n={i18n}
        code="audio_codec_change"
        details={{
          from: { codec: 'aac', sample_rate: 44100 },
          to: { codec: 'aac', sample_rate: 48000 },
        }}
      />,
    );

    expect(screen.getByText('SAMPLE RATE')).toBeInTheDocument();
    expect(screen.getByText('44.1kHz')).toBeInTheDocument();
    expect(screen.getByText('48kHz')).toBeInTheDocument();
  });

  it('renders discontinuity jump, accompanying format change, and reset precedence', () => {
    const { rerender } = render(
      <SplitReasonDetails
        i18n={i18n}
        code="discontinuity"
        details={{
          timestamp_delta_ms: 4200,
          format_change: {
            code: 'resolution_change',
            details: {
              from: { width: 1920, height: 1080 },
              to: { width: 1600, height: 1280 },
            },
          },
        }}
      />,
    );

    expect(screen.getByText('TIMESTAMP JUMP')).toBeInTheDocument();
    expect(screen.getByText('+4.2s')).toBeInTheDocument();
    expect(screen.getByText('RESOLUTION CHANGE')).toBeInTheDocument();
    expect(screen.getByText('1920×1080')).toBeInTheDocument();
    expect(screen.getByText('1600×1280')).toBeInTheDocument();

    rerender(
      <SplitReasonDetails
        i18n={i18n}
        code="discontinuity"
        details={{ timestamp_reset: true, timestamp_delta_ms: -60000 }}
      />,
    );

    expect(screen.getByText('TIMESTAMP RESET')).toBeInTheDocument();
    expect(screen.queryByText('TIMESTAMP JUMP')).not.toBeInTheDocument();
    expect(screen.queryByText('-60.0s')).not.toBeInTheDocument();
  });
});
