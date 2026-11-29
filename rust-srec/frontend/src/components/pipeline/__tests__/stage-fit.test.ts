import { describe, expect, it } from 'vitest';

import { ProcessorContractSchema } from '@/api/schemas';
import {
  findContract,
  partitionByFit,
  stageFit,
  workflowStageFit,
} from '../stage-fit';

const contracts = [
  ProcessorContractSchema.parse({
    processor: 'ass_burnin',
    aliases: ['burn_ass', 'burn_subtitles'],
    accepts: ['video'],
    needs: 'video_with_chat',
    stages: ['paired', 'session'],
  }),
  ProcessorContractSchema.parse({
    processor: 'remux',
    aliases: ['transcode'],
    accepts: ['video', 'audio'],
    stages: ['segment', 'paired', 'session'],
    skips_at_segment: ['chat'],
  }),
  ProcessorContractSchema.parse({
    processor: 'execute',
    checked: false,
    stages: [],
  }),
];

const fitAt =
  (stage: 'segment' | 'paired' | 'session') => (processor: string) =>
    stageFit(findContract(contracts, processor), stage);

describe('stage fit of library items', () => {
  it('groups an aliased burn-in apart at every part and leaves unknown workflows alone', () => {
    const { fitting, misplaced } = partitionByFit(
      ['transcode', 'burn_subtitles', 'execute', 'unknown_processor'],
      fitAt('segment'),
    );
    expect(misplaced).toEqual([
      { item: 'burn_subtitles', suggested: 'paired' },
    ]);
    expect(fitting).toEqual([
      { item: 'transcode', skips: ['chat'] },
      { item: 'execute', skips: [] },
      { item: 'unknown_processor', skips: [] },
    ]);
    expect(fitAt('session')('remux')).toEqual({ fits: true, skips: [] });
    // A workflow with no known stages is not flagged.
    expect(workflowStageFit([], 'segment')).toBeNull();
  });
});
