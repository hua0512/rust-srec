import { memo } from 'react';
import { useFormContext } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { Layers } from 'lucide-react';
import type { Stage } from '@/api/schemas';
import { SettingsCard } from '../settings-card';
import { PipelineTabsSection } from '../shared/pipeline-tabs-section';

/** The global value is the last layer, so it inherits from nothing. */
const GLOBAL_RECORD_DANMU = { field: 'record_danmu', inherits: [] } as const;

interface PipelineConfigCardProps {
  initialStage?: Stage;
  onInitialStageShown?: () => void;
}

export const PipelineConfigCard = memo(
  ({ initialStage, onInitialStageShown }: PipelineConfigCardProps) => {
    const form = useFormContext();

    return (
      <SettingsCard
        title={<Trans>Post-processing</Trans>}
        description={
          <Trans>
            Default post-processing for every recording. Choose the actions to
            run at each stage.
          </Trans>
        }
        icon={Layers}
        iconColor="text-orange-500"
        iconBgColor="bg-orange-500/10"
      >
        <div className="space-y-6">
          <PipelineTabsSection
            form={form}
            names={{
              perSegment: 'pipeline',
              paired: 'paired_segment_pipeline',
              session: 'session_complete_pipeline',
            }}
            dagNames={{
              perSegment: 'global_pipeline',
              paired: 'global_paired_pipeline',
              session: 'global_session_pipeline',
            }}
            recordDanmu={GLOBAL_RECORD_DANMU}
            initialStage={initialStage}
            onInitialStageShown={onInitialStageShown}
            scope="global"
          />
        </div>
      </SettingsCard>
    );
  },
);

PipelineConfigCard.displayName = 'PipelineConfigCard';
