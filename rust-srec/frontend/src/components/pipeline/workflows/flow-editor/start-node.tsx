import { Handle, Position, type Node, type NodeProps } from '@xyflow/react';
import { Play } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import type { Stage } from '@/api/schemas';
import { STAGE_VISUALS } from '@/components/pipeline/stage-visuals';
import { cn } from '@/lib/utils';

type StartNodeData = {
  stage?: Stage;
};

export type StartNode = Node<StartNodeData, 'startNode'>;

/**
 * Explicit source node at the left of the file-flow graph showing what files
 * enter root steps at the current lifecycle stage.
 */
export function StartNode({ data }: NodeProps<StartNode>) {
  const stage = data.stage;
  const visual = stage ? STAGE_VISUALS[stage] : null;
  const Icon = visual?.icon ?? Play;
  const accentClass = visual?.accentClass ?? 'text-primary bg-primary/10';
  const ringClass = visual?.ringClass ?? 'border-primary/30';

  return (
    <div
      className={cn(
        'relative rounded-2xl border bg-card/90 backdrop-blur-md px-3.5 py-2.5 shadow-md min-w-[164px] max-w-[196px]',
        ringClass,
      )}
    >
      <div className="flex items-center gap-2.5">
        <div
          className={cn(
            'p-2 rounded-xl shrink-0 ring-1 ring-inset ring-current/15',
            accentClass,
          )}
        >
          <Icon className="h-4 w-4" />
        </div>
        <div className="min-w-0">
          <p className="text-[10px] font-bold uppercase tracking-wider text-muted-foreground">
            <Trans>Start</Trans>
          </p>
          <p className="text-xs font-semibold text-foreground leading-snug">
            {stage === 'segment' ? (
              <Trans>1 video or 1 chat file</Trans>
            ) : stage === 'paired' ? (
              <Trans>1 video + its chat file</Trans>
            ) : stage === 'session' ? (
              <Trans>All files from stream</Trans>
            ) : (
              <Trans>Incoming files</Trans>
            )}
          </p>
        </div>
      </div>

      <Handle
        type="source"
        position={Position.Right}
        isConnectable={false}
        className="!w-2.5 !h-2.5 !bg-primary !border-2 !border-background !-right-1.5 shadow-lg"
      />
    </div>
  );
}
