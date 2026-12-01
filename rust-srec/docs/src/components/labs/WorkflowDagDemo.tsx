import { useEffect, useState } from 'react';
import { GitBranch, RotateCcw } from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

type NodeStatus = 'pending' | 'running' | 'done' | 'failed' | 'skipped';

export function WorkflowDagDemo() {
  const { t } = useI18n();
  const dag = t.labs.workflowDag;
  const [presetIdx, setPresetIdx] = useState(0);
  const { containerRef, indicator, ready, animated } =
    useSlidingIndicator<HTMLDivElement>(presetIdx);
  const [stage, setStage] = useState(() => dag.presets[0].maxStage);
  const [replayNonce, setReplayNonce] = useState(0);

  const current = dag.presets[presetIdx] ?? dag.presets[0];

  useEffect(() => {
    if (
      typeof window !== 'undefined' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    ) {
      setStage(current.maxStage);
      return;
    }

    setStage(0);
    const timers: number[] = [];
    for (let s = 1; s <= current.maxStage; s += 1) {
      timers.push(window.setTimeout(() => setStage(s), s * 650));
    }
    return () => {
      for (const timer of timers) window.clearTimeout(timer);
    };
  }, [presetIdx, replayNonce, current.maxStage]);

  const getNodeStatus = (nodeId: string, nodeStage: number): NodeStatus => {
    if (stage < nodeStage) return 'pending';
    if (stage === nodeStage && stage < current.maxStage) return 'running';
    return current.finalStatus[nodeId] ?? 'done';
  };

  const statusColor = (st: NodeStatus) => {
    switch (st) {
      case 'done':
        return { border: 'var(--ok)', bg: 'var(--ok-soft)', text: 'var(--ok)' };
      case 'running':
        return { border: 'var(--brand)', bg: 'var(--brand-soft)', text: 'var(--brand)' };
      case 'failed':
        return { border: 'var(--err)', bg: 'var(--err-soft)', text: 'var(--err)' };
      case 'skipped':
        return { border: 'var(--warn)', bg: 'var(--warn-soft)', text: 'var(--warn)' };
      default:
        return { border: 'var(--border)', bg: 'var(--chrome)', text: 'var(--subtle)' };
    }
  };

  const nodeWidth = current.id === 'archive' ? 144 : 130;

  return (
    <div className="not-prose my-6 overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-xs">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/60 px-4 py-2.5">
        <div>
          <div className="flex items-center gap-1.5 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--brand)]">
            <GitBranch className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{dag.eyebrow}</span>
          </div>
          <p className="text-[12.5px] text-[var(--muted)]">{dag.subtitle}</p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div
            ref={containerRef}
            role="tablist"
            aria-label={dag.presetsAria}
            className="relative flex items-center gap-0.5 rounded-xl border border-[var(--border)] bg-[var(--chrome)]/75 p-0.5"
          >
            <SlidingIndicator indicator={indicator} animated={animated} className="rounded-lg" />
            {dag.presets.map((preset, idx) => {
              const active = idx === presetIdx;
              return (
                <button
                  key={preset.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  data-tab-active={active ? 'true' : undefined}
                  onClick={() => {
                    setPresetIdx(idx);
                    setReplayNonce((n) => n + 1);
                  }}
                  className={`relative z-10 cursor-pointer rounded-lg px-2.5 py-1 font-mono text-[11.5px] font-medium transition-colors ${
                    active
                      ? ready
                        ? 'text-[var(--fg)]'
                        : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                      : 'text-[var(--muted)] hover:text-[var(--fg)]'
                  }`}
                >
                  {preset.label}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            onClick={() => setReplayNonce((n) => n + 1)}
            className="group inline-flex cursor-pointer items-center gap-1 rounded-xl border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 font-mono text-[11.5px] font-medium text-[var(--fg)] shadow-2xs transition-all hover:border-[var(--border-strong)] active:scale-[0.97]"
          >
            <RotateCcw
              className="h-3 w-3 text-[var(--brand)] transition-transform duration-200 group-hover:-rotate-45"
              aria-hidden="true"
            />
            <span>{dag.replay}</span>
          </button>
        </div>
      </div>

      <div className="space-y-3 p-4">
        <div className="overflow-x-auto rounded-xl border border-[var(--border)] bg-[var(--bg)] p-3">
          <svg
            viewBox="0 0 676 210"
            className="h-auto min-w-[580px] w-full"
            role="img"
            aria-label={current.label}
          >
            {/* Edges */}
            {current.edges.map((edge) => {
              const fromNode = current.nodes.find((n) => n.id === edge.from);
              const toNode = current.nodes.find((n) => n.id === edge.to);
              const fromSt = fromNode ? getNodeStatus(fromNode.id, fromNode.stage) : 'pending';
              const toSt = toNode ? getNodeStatus(toNode.id, toNode.stage) : 'pending';
              const isFlowing = toSt === 'running' || (fromSt === 'done' && toSt === 'done');
              const isSkipped = toSt === 'skipped';
              return (
                <path
                  key={edge.id}
                  d={edge.path}
                  fill="none"
                  stroke={
                    isSkipped
                      ? 'var(--warn)'
                      : isFlowing
                        ? 'var(--brand)'
                        : 'var(--border-strong)'
                  }
                  strokeWidth={isFlowing ? 2 : 1.5}
                  strokeOpacity={isSkipped ? 0.5 : isFlowing ? 0.9 : 0.75}
                  className={toSt === 'running' ? 'rs-dag-active' : undefined}
                />
              );
            })}

            {/* Nodes */}
            {current.nodes.map((node) => {
              const st = getNodeStatus(node.id, node.stage);
              const palette = statusColor(st);
              return (
                <g key={node.id} transform={`translate(${node.x}, ${node.y})`}>
                  <rect
                    width={nodeWidth}
                    height={60}
                    rx={10}
                    fill="var(--surface)"
                    stroke={palette.border}
                    strokeWidth={1.5}
                  />
                  <rect
                    x={8}
                    y={8}
                    width={nodeWidth - 16}
                    height={16}
                    rx={4}
                    fill={palette.bg}
                  />
                  <text
                    x={14}
                    y={19.5}
                    fontSize={9.5}
                    fontFamily="var(--font-mono)"
                    fontWeight={600}
                    fill={palette.text}
                  >
                    {dag.statusLabels[st]}
                  </text>
                  <text
                    x={10}
                    y={38}
                    fontSize={12}
                    fontWeight={600}
                    fill="var(--fg)"
                  >
                    {node.title}
                  </text>
                  <text
                    x={10}
                    y={52}
                    fontSize={10}
                    fontFamily="var(--font-mono)"
                    fill="var(--subtle)"
                  >
                    {node.sub}
                  </text>
                </g>
              );
            })}
          </svg>
        </div>

        <p className="text-[13.5px] leading-relaxed text-[var(--muted)]">{current.summary}</p>
      </div>
    </div>
  );
}
