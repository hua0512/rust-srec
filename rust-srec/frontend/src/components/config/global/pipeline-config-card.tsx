import { memo } from 'react';
import { getRouteApi } from '@tanstack/react-router';
import { useFormContext } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { Layers } from 'lucide-react';
import { SettingsCard } from '../settings-card';
import { PipelineTabsSection } from '../shared/pipeline-tabs-section';

/** The global value is the last layer, so it inherits from nothing. */
const GLOBAL_RECORD_DANMU = { field: 'record_danmu', inherits: [] } as const;

const globalRoute = getRouteApi('/_authed/_dashboard/config/global');

export const PipelineConfigCard = memo(() => {
  const form = useFormContext();
  const { stage } = globalRoute.useSearch();

  return (
    <div className="space-y-6">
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
            initialStage={stage}
            scope="global"
          />
        </div>
      </SettingsCard>
    </div>
  );
});

PipelineConfigCard.displayName = 'PipelineConfigCard';
