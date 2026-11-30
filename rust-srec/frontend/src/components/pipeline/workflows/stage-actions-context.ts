import { createContext, useContext } from 'react';
import type { PipelineStep, Stage } from '@/api/schemas';

/**
 * Lets a stage's step editor act on the other stages of the same form without prop-drilling
 * their form fields. Provided by `PipelineTabsSection`; absent on the Workflows page, whose
 * workflows are not tied to a stage.
 */
export interface StageActions {
  /** Whether `stage` has a field in this form. */
  canEdit: (stage: Stage) => boolean;
  /**
   * Whether `stage` has no steps of its own here and so inherits from a wider scope, which may
   * itself set none. Adding or moving a step there gives it its own steps instead.
   */
  inherits: (stage: Stage) => boolean;
  /** Appends a new step to `stage` and shows that stage. */
  addStep: (stage: Stage, step: PipelineStep) => void;
  /**
   * Moves step `stepId` from one stage to another and shows the target, with a toast offering
   * Undo. When `targetIndex` is given and the target is a linear chain, inserts at that slot.
   * Only the form changes; nothing is stored until it is saved.
   */
  moveStep: (
    from: Stage,
    stepId: string,
    to: Stage,
    targetIndex?: number,
  ) => void;
}

export const StageActionsContext = createContext<StageActions | null>(null);

export function useStageActions(): StageActions | null {
  return useContext(StageActionsContext);
}
