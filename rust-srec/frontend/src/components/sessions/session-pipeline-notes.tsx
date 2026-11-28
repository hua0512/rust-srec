import { MessageSquareOff } from 'lucide-react';
import { plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { z } from 'zod';
import type { SessionSchema } from '@/api/schemas';
import { Callout } from '@/components/shared/callout';
import { STAGE_LABELS } from '@/components/pipeline/stage-fit';

type PipelineNotes = z.infer<typeof SessionSchema>['pipeline_notes'];

/**
 * Explains post-processing that never ran for this session, such as "Part + chat ready" skipping
 * parts that had no chat. Renders nothing when there is nothing to report.
 */
export function SessionPipelineNotes({ notes }: { notes: PipelineNotes }) {
  const { i18n } = useLingui();
  const skipped = notes?.paired_skipped;
  if (!skipped || skipped.total <= 0) return null;

  const stage = i18n._(STAGE_LABELS.paired);
  const count = skipped.total;
  const text =
    skipped.reason === 'danmu_disabled'
      ? t(
          i18n,
        )`“${stage}” did not run for ${plural(count, { one: '# part', other: '# parts' })} because Record Danmu is off.`
      : skipped.reason === 'no_danmu_collected'
        ? t(
            i18n,
          )`“${stage}” did not run for ${plural(count, { one: '# part', other: '# parts' })} because no chat was collected.`
        : t(
            i18n,
          )`“${stage}” did not run for ${plural(count, { one: '# part', other: '# parts' })} because they had no chat.`;

  return (
    <div className="mb-6">
      <Callout tone="info" icon={MessageSquareOff}>
        {text}
      </Callout>
    </div>
  );
}
