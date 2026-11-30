import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { Clock, Combine, Layers } from 'lucide-react';
import type { Stage } from '@/api/schemas';

export interface StageVisual {
  number: number;
  icon: typeof Layers;
  /** Pill badge classes for numbered stage tags (timeline columns & preview cards). */
  badgeClass: string;
  /** Icon chip classes for the graph Start node. */
  accentClass: string;
  /** Border ring classes for the graph Start node. */
  ringClass: string;
  /** Short description of the files arriving at this stage. */
  arrivesLabel: MessageDescriptor;
}

/** Shared visual metadata for the three recording lifecycle stages. */
export const STAGE_VISUALS: Record<Stage, StageVisual> = {
  segment: {
    number: 1,
    icon: Layers,
    badgeClass:
      'bg-blue-500/10 text-blue-600 dark:text-blue-400 border-blue-500/20',
    accentClass: 'text-blue-600 dark:text-blue-400 bg-blue-500/10',
    ringClass: 'border-blue-500/30',
    arrivesLabel: msg`Video or chat file`,
  },
  paired: {
    number: 2,
    icon: Combine,
    badgeClass:
      'bg-orange-500/10 text-orange-600 dark:text-orange-400 border-orange-500/20',
    accentClass: 'text-orange-600 dark:text-orange-400 bg-orange-500/10',
    ringClass: 'border-orange-500/30',
    arrivesLabel: msg`Video + chat pair`,
  },
  session: {
    number: 3,
    icon: Clock,
    badgeClass:
      'bg-violet-500/10 text-violet-600 dark:text-violet-400 border-violet-500/20',
    accentClass: 'text-violet-600 dark:text-violet-400 bg-violet-500/10',
    ringClass: 'border-violet-500/30',
    arrivesLabel: msg`All stream files`,
  },
};
