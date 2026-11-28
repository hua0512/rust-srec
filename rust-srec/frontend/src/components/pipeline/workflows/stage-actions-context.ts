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
  /** Appends a new step to `stage` and shows that stage. */
  addStep: (stage: Stage, step: PipelineStep) => void;
}

export const StageActionsContext = createContext<StageActions | null>(null);

export function useStageActions(): StageActions | null {
  return useContext(StageActionsContext);
}
