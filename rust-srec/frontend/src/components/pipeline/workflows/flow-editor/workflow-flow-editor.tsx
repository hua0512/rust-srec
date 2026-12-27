import {
  useCallback,
  useEffect,
  useState,
  memo,
  useMemo,
  useRef,
  type CSSProperties,
} from 'react';
import {
  ReactFlow,
  Background,
  Controls,
  useNodesState,
  useEdgesState,
  MarkerType,
  Panel,
  ConnectionMode,
  useReactFlow,
  ReactFlowProvider,
  useNodesInitialized,
  type Connection,
  type DefaultEdgeOptions,
  type Edge,
  type Node,
  type NodeChangeset,
} from '@xyflow/react';
import reactFlowStylesheet from '@xyflow/react/dist/style.css?url';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { LayoutGrid } from 'lucide-react';
import { toast } from 'sonner';

import { GraphViewport } from '../../graph-shared';
import type { DagStepDefinition, Stage, ValidationIssue } from '@/api/schemas';
import {
  getPipelineStepDisplayName,
  summarizePresetConfig,
} from '@/components/pipeline/preset-summary';
import { useStepsSimulation } from '@/components/pipeline/simulation/use-simulation';
import { useProcessorContracts } from '@/components/pipeline/stage-fit';
import { resolveStepDetails } from '@/components/pipeline/step-details';
import { Button } from '@/components/ui/button';
import {
  addStepDependency,
  passToNextStage,
  removeStep,
} from '../step-operations';
import { useReferencedPresets, useReferencedWorkflows } from '../preset-lookup';
import {
  buildPresetProcessorMap,
  getDeleteAfterTransformStepIds,
} from '../delete-warning';
import { PresetLookupStatus } from '../preset-lookup-status';
import { useStageActions } from '../stage-actions-context';
import {
  dagFileFlow,
  formatEdgeFlowLabel,
  formatStartLabel,
  handsOnVideo,
  START_NODE_ID,
  type StepFlowInfo,
} from './file-flow';
import { getInitialNodePosition, getLayoutedElements } from './layout';
import { StartNode } from './start-node';
import { StepNode } from './step-node';

const nodeTypes = {
  startNode: StartNode,
  stepNode: StepNode,
};

const edgeColor = 'rgba(59, 130, 246, 0.68)';
const destructiveEdgeColor = 'rgba(239, 68, 68, 0.85)';

const normalLabelStyle = {
  fill: 'var(--foreground)',
  fontSize: 11,
  fontWeight: 600,
};
const normalLabelBgStyle = {
  fill: 'var(--card)',
  fillOpacity: 0.94,
  stroke: 'var(--border)',
  strokeWidth: 1,
};

const destructiveLabelStyle = {
  fill: '#ef4444',
  fontSize: 11,
  fontWeight: 700,
};
const destructiveLabelBgStyle = {
  fill: 'var(--card)',
  fillOpacity: 0.95,
  stroke: 'rgba(239, 68, 68, 0.45)',
  strokeWidth: 1,
};

const defaultEdgeOptions: DefaultEdgeOptions & {
  pathOptions: { borderRadius: number; offset: number };
} = {
  style: { strokeWidth: 1.8, stroke: edgeColor },
  type: 'smoothstep',
  pathOptions: { borderRadius: 12, offset: 28 },
  markerEnd: {
    type: MarkerType.ArrowClosed,
    color: edgeColor,
  },
  labelBgPadding: [6, 3],
  labelBgBorderRadius: 6,
};

function makeLabeledEdge({
  id,
  source,
  target,
  label,
  redEnd,
  dashed = false,
  deletable,
}: {
  id: string;
  source: string;
  target: string;
  /** Absent until it is known what flows along the edge. */
  label: string | undefined;
  redEnd: boolean;
  dashed?: boolean;
  deletable?: boolean;
}): Edge {
  const stroke = redEnd ? destructiveEdgeColor : edgeColor;
  return {
    id,
    source,
    target,
    ...(deletable === false ? { deletable: false } : {}),
    ...defaultEdgeOptions,
    label,
    labelStyle: redEnd ? destructiveLabelStyle : normalLabelStyle,
    labelBgStyle: redEnd ? destructiveLabelBgStyle : normalLabelBgStyle,
    style: {
      strokeWidth: 1.8,
      stroke,
      ...(dashed ? { strokeDasharray: '5 4' } : {}),
    },
    markerEnd: {
      type: MarkerType.ArrowClosed,
      color: stroke,
    },
  };
}

function buildFlowEdges({
  steps,
  fileFlow,
  stage,
  i18n,
}: {
  steps: readonly DagStepDefinition[];
  fileFlow: ReadonlyMap<string, StepFlowInfo>;
  stage?: Stage;
  i18n: ReturnType<typeof useLingui>['i18n'];
}): Edge[] {
  const startEdges = steps
    .filter((s) => (s.depends_on ?? []).length === 0)
    .map((root) =>
      makeLabeledEdge({
        id: `e-${START_NODE_ID}-${root.id}`,
        source: START_NODE_ID,
        target: root.id,
        deletable: false,
        redEnd: Boolean(fileFlow.get(root.id)?.takesFilesAway),
        label: formatStartLabel(stage, i18n),
      }),
    );

  const dependencyEdges = steps.flatMap((s) => {
    const targetFlow = fileFlow.get(s.id);
    return (s.depends_on ?? []).map((depId) => {
      const sourceFlow = fileFlow.get(depId);
      const consumesAll = Boolean(sourceFlow?.consumesAll);
      return makeLabeledEdge({
        id: `e-${depId}-${s.id}`,
        source: depId,
        target: s.id,
        redEnd: consumesAll || Boolean(targetFlow?.takesFilesAway),
        dashed: consumesAll,
        label: sourceFlow && formatEdgeFlowLabel(sourceFlow.outputs, i18n),
      });
    });
  });

  return [...startEdges, ...dependencyEdges];
}

interface WorkflowFlowEditorProps {
  steps: DagStepDefinition[];
  onUpdateSteps: (steps: DagStepDefinition[]) => void;
  onEditStep?: (id: string) => void;
  onReplaceStep?: (id: string) => void;
  stage?: Stage;
  issues?: ValidationIssue[];
}

const WorkflowFlowEditorInner = memo(
  ({
    steps,
    onUpdateSteps,
    onEditStep,
    onReplaceStep,
    stage,
    issues,
  }: WorkflowFlowEditorProps) => {
    const { i18n } = useLingui();
    const stageActions = useStageActions();
    const [nodes, setNodes, onNodesChange] = useNodesState<Node>([]);
    const [edges, setEdges, onEdgesChange] = useEdgesState<Edge>([]);
    const [hasLaidOut, setHasLaidOut] = useState(false);
    const nodesInitialized = useNodesInitialized();
    const { fitView } = useReactFlow();
    const lastLayoutTopologyRef = useRef<string | null>(null);
    const hasManualPositionsRef = useRef(false);

    const topologyKey = useMemo(
      () =>
        steps
          .map(
            (step) =>
              `${step.id}:${[...(step.depends_on ?? [])].sort().join(',')}`,
          )
          .sort()
          .join('|'),
      [steps],
    );

    const workflows = useReferencedWorkflows(steps);
    const allStepsWithInner = useMemo(
      () => [...steps, ...workflows.flatMap((workflow) => workflow.dag.steps)],
      [steps, workflows],
    );
    const lookup = useReferencedPresets(allStepsWithInner);
    const contracts = useProcessorContracts();
    const simulation = useStepsSimulation(steps, stage);

    const warnedStepIds = useMemo(
      () =>
        getDeleteAfterTransformStepIds(
          steps,
          buildPresetProcessorMap(lookup.presets),
          contracts,
        ),
      [steps, lookup.presets, contracts],
    );

    const fileFlow = useMemo(
      () => dagFileFlow(steps, stage ?? 'session', simulation),
      [steps, stage, simulation],
    );

    const issuesByStepId = useMemo(() => {
      const map = new Map<string, ValidationIssue[]>();
      for (const issue of issues ?? []) {
        if (!issue.step_id) continue;
        const list = map.get(issue.step_id);
        if (list) list.push(issue);
        else map.set(issue.step_id, [issue]);
      }
      return map;
    }, [issues]);

    const handleRemoveStep = useCallback(
      (id: string) => onUpdateSteps(removeStep(steps, id)),
      [steps, onUpdateSteps],
    );

    // A node deleted with the keyboard is a removed step. React Flow would take the node and its
    // edges off the canvas instead, which cuts the steps after it loose, or changes no step at all
    // when only the Start edge leads to the node.
    const handleBeforeDelete = useCallback(
      async ({ nodes: removed }: { nodes: Node[] }) => {
        if (removed.length === 0) return true;
        onUpdateSteps(
          removed.reduce((next, node) => removeStep(next, node.id), steps),
        );
        return false;
      },
      [steps, onUpdateSteps],
    );

    const handleAddDependency = useCallback(
      (targetId: string, sourceId: string) => {
        const next = addStepDependency(steps, targetId, sourceId);
        if (next !== steps) {
          onUpdateSteps(next);
        }
      },
      [steps, onUpdateSteps],
    );

    const handlePassToNextStage = useCallback(
      (stepId: string) => onUpdateSteps(passToNextStage(steps, stepId)),
      [steps, onUpdateSteps],
    );

    const handleMoveToStage = useCallback(
      (stepId: string, target: Stage) => {
        if (!stage || !stageActions?.canEdit(target)) return;
        stageActions.moveStep(stage, stepId, target);
      },
      [stage, stageActions],
    );

    const canMoveToStage = useCallback(
      (target: Stage) => Boolean(stageActions?.canEdit(target)),
      [stageActions],
    );

    const handleNodesChange = useCallback(
      (changes: NodeChangeset<Node>) => {
        if (changes.getByType('position').some((change) => change.dragging)) {
          hasManualPositionsRef.current = true;
        }
        onNodesChange(changes);
      },
      [onNodesChange],
    );

    // Sync from props
    useEffect(() => {
      // 1. Generate virtual Start -> root edges and real dependency edges with file-flow labels.
      const newEdges = buildFlowEdges({ steps, fileFlow, stage, i18n });

      // 2. Generate Nodes (Merge strategy)
      // We use a functional update to ensure we're working with the very latest node state
      // when calculating the merge, preventing stale closures.
      setNodes((currentNodes) => {
        if (steps.length === 0) {
          lastLayoutTopologyRef.current = null;
          hasManualPositionsRef.current = false;
          return [];
        }

        const currentNodeMap = new Map(currentNodes.map((n) => [n.id, n]));
        const stepIds = new Set(steps.map((step) => step.id));
        const layoutContext = currentNodes.filter(
          (node) => node.id === START_NODE_ID || stepIds.has(node.id),
        );

        const existingStart = currentNodeMap.get(START_NODE_ID);
        const startNode: Node = existingStart
          ? {
              ...existingStart,
              deletable: false,
              connectable: false,
              draggable: false,
              data: { stage },
            }
          : {
              id: START_NODE_ID,
              type: 'startNode',
              deletable: false,
              connectable: false,
              draggable: false,
              position: { x: 50, y: 50 },
              data: { stage },
            };
        if (!existingStart) {
          layoutContext.push(startNode);
        }

        const nextStepNodes = steps.map((s) => {
          const existing = currentNodeMap.get(s.id);
          const flowInfo = fileFlow.get(s.id);
          const nodeIssues = issuesByStepId.get(s.id);
          const displayName = getPipelineStepDisplayName(
            s.step,
            i18n,
            lookup.presets,
            workflows,
          );
          const details =
            s.step.type === 'workflow'
              ? null
              : resolveStepDetails(s.step, lookup.presets);
          const summary = details?.processor
            ? summarizePresetConfig(i18n, details.processor, details.config)
            : null;

          const nodeData = {
            dagStep: s,
            id: s.id,
            displayName,
            summary,
            onEdit: onEditStep,
            onRemove: handleRemoveStep,
            onReplace: onReplaceStep,
            hasDeleteWarning: warnedStepIds.has(s.id),
            isDestructive: flowInfo?.destructive ?? false,
            issues: nodeIssues,
            stage,
            videoFixSource: flowInfo?.videoFixSource,
            onAddDependency: handleAddDependency,
            onPassToNextStage: handsOnVideo(flowInfo)
              ? handlePassToNextStage
              : undefined,
            canMoveToStage: stageActions ? canMoveToStage : undefined,
            onMoveToStage:
              stage && stageActions ? handleMoveToStage : undefined,
          };

          if (existing) {
            return {
              ...existing,
              data: nodeData,
            };
          }

          const deps = s.depends_on ?? [];
          const newNode: Node = {
            id: s.id,
            type: 'stepNode',
            position: getInitialNodePosition(
              layoutContext,
              deps.length > 0 ? deps : [START_NODE_ID],
            ),
            data: nodeData,
          };
          layoutContext.push(newNode);
          return newNode;
        });

        return [startNode, ...nextStepNodes];
      });

      setEdges(newEdges);
    }, [
      steps,
      stage,
      fileFlow,
      issuesByStepId,
      lookup.presets,
      workflows,
      i18n,
      onEditStep,
      onReplaceStep,
      handleRemoveStep,
      handleAddDependency,
      handlePassToNextStage,
      handleMoveToStage,
      canMoveToStage,
      stageActions,
      setNodes,
      setEdges,
      warnedStepIds,
    ]);

    useEffect(() => {
      const expectedNodeIds = new Set(steps.map((step) => step.id));
      if (steps.length > 0) {
        expectedNodeIds.add(START_NODE_ID);
      }
      const expectedEdgeIds = new Set([
        ...steps
          .filter((step) => (step.depends_on ?? []).length === 0)
          .map((step) => `e-${START_NODE_ID}-${step.id}`),
        ...steps.flatMap((step) =>
          (step.depends_on ?? []).map(
            (dependencyId) => `e-${dependencyId}-${step.id}`,
          ),
        ),
      ]);
      const graphMatchesTopology =
        nodes.length === expectedNodeIds.size &&
        edges.length === expectedEdgeIds.size &&
        nodes.every((node) => expectedNodeIds.has(node.id)) &&
        edges.every((edge) => expectedEdgeIds.has(edge.id));
      const canAutomaticallyLayout =
        lastLayoutTopologyRef.current === null ||
        !hasManualPositionsRef.current;
      const needsLayout =
        nodes.length > 0 &&
        nodesInitialized &&
        graphMatchesTopology &&
        canAutomaticallyLayout &&
        lastLayoutTopologyRef.current !== topologyKey;

      if (needsLayout) {
        const { nodes: layoutedNodes, edges: layoutedEdges } =
          getLayoutedElements(nodes, edges);

        setNodes([...layoutedNodes]);
        setEdges([...layoutedEdges]);
        setHasLaidOut(true);
        lastLayoutTopologyRef.current = topologyKey;

        window.requestAnimationFrame(() => {
          void fitView({ padding: 0.14, duration: 200 });
        });
      }
    }, [
      nodes,
      edges,
      nodesInitialized,
      setNodes,
      setEdges,
      fitView,
      steps,
      topologyKey,
    ]);

    const onConnect = useCallback(
      (params: Connection) => {
        if (
          !params.source ||
          !params.target ||
          params.source === params.target ||
          params.source === START_NODE_ID ||
          params.target === START_NODE_ID
        ) {
          return;
        }

        // Avoid duplicate edges
        if (
          edges.some(
            (e) => e.source === params.source && e.target === params.target,
          )
        ) {
          return;
        }

        const next = addStepDependency(steps, params.target, params.source);
        if (next === steps) {
          toast.error(
            i18n._(
              msg`Not linked, because these steps would wait for each other.`,
            ),
          );
          return;
        }
        onUpdateSteps(next);
      },
      [edges, i18n, steps, onUpdateSteps],
    );

    const onEdgeDelete = useCallback(
      (edgesToDelete: Edge[]) => {
        const realEdges = edgesToDelete.filter(
          (e) => e.source !== START_NODE_ID,
        );
        if (realEdges.length === 0) return;

        const updatedSteps = steps.map((s) => ({
          ...s,
          depends_on: (s.depends_on || []).filter(
            (depId) =>
              !realEdges.some((e) => e.source === depId && e.target === s.id),
          ),
        }));
        onUpdateSteps(updatedSteps);
      },
      [steps, onUpdateSteps],
    );

    const handleLayout = useCallback(() => {
      hasManualPositionsRef.current = false;
      const { nodes: layoutedNodes, edges: layoutedEdges } =
        getLayoutedElements(nodes, edges);
      setNodes([...layoutedNodes]);
      setEdges([...layoutedEdges]);
      lastLayoutTopologyRef.current = topologyKey;
      window.requestAnimationFrame(() => {
        void fitView({ padding: 0.14, duration: 200 });
      });
    }, [nodes, edges, setNodes, setEdges, topologyKey, fitView]);

    return (
      <div className="h-full min-h-0 flex flex-col">
        <PresetLookupStatus {...lookup} />
        <GraphViewport className="flex-1 min-h-0">
          <ReactFlow
            style={
              {
                '--xy-controls-button-background-color': 'var(--card-surface)',
                '--xy-controls-button-background-color-hover': 'var(--accent)',
                '--xy-controls-button-color': 'var(--foreground)',
                '--xy-controls-button-color-hover': 'var(--accent-foreground)',
                '--xy-controls-button-border-color':
                  'var(--card-border, var(--border))',
              } as CSSProperties
            }
            nodes={nodes}
            edges={edges}
            onNodesChange={handleNodesChange}
            onEdgesChange={onEdgesChange}
            onConnect={onConnect}
            onBeforeDelete={handleBeforeDelete}
            onEdgesDelete={onEdgeDelete}
            nodeTypes={nodeTypes}
            defaultEdgeOptions={defaultEdgeOptions}
            connectionMode={ConnectionMode.Loose}
            minZoom={0.25}
            fitView={!hasLaidOut} // Only fit view on initial load
            fitViewOptions={{ padding: 0.14 }}
          >
            <Background
              variant={'dots' as any}
              color="currentColor"
              gap={20}
              size={1}
              className="opacity-[0.04]"
            />
            <Controls className="!bg-card-surface !border-solid ![border-width:var(--card-border-width,1px)] !border-card-border ![backdrop-filter:var(--card-backdrop,blur(12px))] ![box-shadow:var(--card-shadow)] !rounded-lg overflow-hidden" />

            <Panel position="top-right" className="flex gap-2">
              <div className="bg-card-surface [backdrop-filter:var(--card-backdrop,blur(12px))] border-solid [border-width:var(--card-border-width,1px)] border-card-border rounded-lg p-1 flex gap-1 [box-shadow:var(--card-shadow)]">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-8 px-3 hover:bg-muted/50 text-foreground/70"
                  onClick={handleLayout}
                >
                  <LayoutGrid className="h-3.5 w-3.5 mr-2" />
                  <span className="text-[10px] font-bold uppercase tracking-wider">
                    <Trans>Auto Layout</Trans>
                  </span>
                </Button>
              </div>
            </Panel>

            <Panel position="bottom-center">
              <div className="bg-card-surface [backdrop-filter:var(--card-backdrop,blur(12px))] border-solid [border-width:var(--card-border-width,1px)] border-primary/25 rounded-(--badge-radius,9999px) px-5 py-2 flex items-center gap-3 [box-shadow:var(--card-shadow)]">
                <span className="h-2 w-2 shrink-0 rounded-full bg-primary" />
                <span className="text-[10px] font-black uppercase tracking-[0.2em] text-foreground/70">
                  <Trans>Drag from edge to link steps</Trans>
                </span>
              </div>
            </Panel>
          </ReactFlow>
        </GraphViewport>
      </div>
    );
  },
);

WorkflowFlowEditorInner.displayName = 'WorkflowFlowEditorInner';

export const WorkflowFlowEditor = memo((props: WorkflowFlowEditorProps) => {
  return (
    <>
      <link rel="stylesheet" href={reactFlowStylesheet} precedence="default" />
      <ReactFlowProvider>
        <WorkflowFlowEditorInner {...props} />
      </ReactFlowProvider>
    </>
  );
});

WorkflowFlowEditor.displayName = 'WorkflowFlowEditor';
