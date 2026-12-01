import type { ComponentType } from 'react';
import { getLabNamesForSlug } from '../../lib/docs';

export type LabComponent = ComponentType<any>;

const labLoaders: Record<string, () => Promise<{ [key: string]: LabComponent }>> = {
  AnimatedFlowDemo: () => import('./AnimatedFlowDemo'),
  ConfigLayersDemo: () => import('./ConfigLayersDemo'),
  StreamRepairDemo: () => import('./StreamRepairDemo'),
  WorkflowDagDemo: () => import('./WorkflowDagDemo'),
  SupportCards: () => import('./SupportCards'),
};

const cachedLabs = new Map<string, LabComponent>();

export function getCachedLabsForSlug(
  canonicalSlug: string,
): Record<string, LabComponent> {
  const result: Record<string, LabComponent> = {};
  for (const name of getLabNamesForSlug(canonicalSlug)) {
    const comp = cachedLabs.get(name);
    if (comp) {
      result[name] = comp;
    }
  }
  return result;
}

export async function loadLabsForSlug(
  canonicalSlug: string,
): Promise<Record<string, LabComponent>> {
  const names = getLabNamesForSlug(canonicalSlug);
  await Promise.all(
    names.map(async (name) => {
      if (cachedLabs.has(name)) return;
      const loader = labLoaders[name];
      if (!loader) return;
      const mod = await loader();
      const comp = mod[name] ?? mod.default;
      if (comp) {
        cachedLabs.set(name, comp);
      }
    }),
  );
  return getCachedLabsForSlug(canonicalSlug);
}
