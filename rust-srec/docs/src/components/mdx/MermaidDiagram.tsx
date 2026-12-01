import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import {
  Check,
  Copy,
  Maximize2,
  RotateCcw,
  X,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import { useI18n } from '../../i18n/context';

const useIsomorphicLayoutEffect =
  typeof window !== 'undefined' ? useLayoutEffect : useEffect;

const MIN_INLINE_SCALE = 0.5;
const MAX_INLINE_SCALE = 4;
const MIN_MODAL_SCALE = 0.2;
const MAX_MODAL_SCALE = 5;

function clamp(v: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, v));
}

function parseSvgDimensions(svg?: string): { width: number; height: number } {
  if (!svg) return { width: 800, height: 400 };
  const vbMatch = svg.match(
    /viewBox=["']\s*[-\d.]+\s+[-\d.]+\s+([\d.]+)\s+([\d.]+)\s*["']/i,
  );
  if (vbMatch) {
    const width = Number(vbMatch[1]);
    const height = Number(vbMatch[2]);
    if (Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0) {
      return { width, height };
    }
  }
  const wMatch = svg.match(/\bwidth=["']([\d.]+)(?:px)?["']/i);
  const hMatch = svg.match(/\bheight=["']([\d.]+)(?:px)?["']/i);
  const w = wMatch ? Number(wMatch[1]) : 0;
  const h = hMatch ? Number(hMatch[1]) : 0;
  if (Number.isFinite(w) && Number.isFinite(h) && w > 0 && h > 0) {
    return { width: w, height: h };
  }
  return { width: 800, height: 400 };
}

interface ViewState {
  scale: number;
  x: number;
  y: number;
}

export function MermaidDiagram({
  code,
  svg,
}: {
  code: string;
  svg?: string;
}) {
  const { t } = useI18n();
  const dims = useMemo(() => parseSvgDimensions(svg), [svg]);

  const [copied, setCopied] = useState(false);
  const [expanded, setExpanded] = useState(false);

  // Inline zoom & pan state
  const [inlineView, setInlineView] = useState<ViewState>({ scale: 1, x: 0, y: 0 });
  const [inlineDragging, setInlineDragging] = useState(false);
  const [inlineSmooth, setInlineSmooth] = useState(false);
  const inlineViewportRef = useRef<HTMLDivElement>(null);
  const inlineDragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    origX: number;
    origY: number;
  } | null>(null);

  // Fullscreen interactive canvas state
  const [modalView, setModalView] = useState<ViewState>({ scale: 1, x: 0, y: 0 });
  const modalViewRef = useRef<ViewState>(modalView);
  modalViewRef.current = modalView;
  const [modalDragging, setModalDragging] = useState(false);
  const [modalSmooth, setModalSmooth] = useState(false);
  const modalViewportRef = useRef<HTMLDivElement>(null);
  const backdropPointerDownRef = useRef(false);
  const pointersRef = useRef<Map<number, { x: number; y: number }>>(new Map());
  const modalDragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    origX: number;
    origY: number;
  } | null>(null);
  const modalPinchRef = useRef<{
    dist: number;
    midX: number;
    midY: number;
    scale: number;
    x: number;
    y: number;
  } | null>(null);

  const inlineScale = inlineView.scale;
  const isInlineTransformed =
    inlineView.scale !== 1 || inlineView.x !== 0 || inlineView.y !== 0;

  const computeFitView = useCallback((): ViewState => {
    const vp = modalViewportRef.current;
    if (!vp) return { scale: 1, x: 0, y: 0 };
    const rect = vp.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) return { scale: 1, x: 0, y: 0 };
    const pad = 48;
    const fitScale = clamp(
      Math.min((rect.width - pad) / dims.width, (rect.height - pad) / dims.height),
      MIN_MODAL_SCALE,
      1.6,
    );
    return {
      scale: fitScale,
      x: (rect.width - dims.width * fitScale) / 2,
      y: (rect.height - dims.height * fitScale) / 2,
    };
  }, [dims.height, dims.width]);

  const setModalScaleCentered = useCallback(
    (scale: number, smooth = true) => {
      const vp = modalViewportRef.current;
      const clampedScale = clamp(scale, MIN_MODAL_SCALE, MAX_MODAL_SCALE);
      setModalSmooth(smooth);
      if (!vp) {
        setModalView({ scale: clampedScale, x: 0, y: 0 });
        return;
      }
      const rect = vp.getBoundingClientRect();
      setModalView({
        scale: clampedScale,
        x: (rect.width - dims.width * clampedScale) / 2,
        y: (rect.height - dims.height * clampedScale) / 2,
      });
    },
    [dims.height, dims.width],
  );

  const zoomModalAroundCenter = useCallback((factor: number) => {
    const vp = modalViewportRef.current;
    setModalSmooth(true);
    setModalView((prev) => {
      const nextScale = clamp(prev.scale * factor, MIN_MODAL_SCALE, MAX_MODAL_SCALE);
      if (!vp) return { ...prev, scale: nextScale };
      const rect = vp.getBoundingClientRect();
      const cx = rect.width / 2;
      const cy = rect.height / 2;
      const ratio = nextScale / prev.scale;
      return {
        scale: nextScale,
        x: cx - (cx - prev.x) * ratio,
        y: cy - (cy - prev.y) * ratio,
      };
    });
  }, []);

  const resetModalToFit = useCallback(
    (smooth = true) => {
      setModalSmooth(smooth);
      setModalView(computeFitView());
    },
    [computeFitView],
  );

  // Ctrl / Cmd + Wheel zoom in inline card (leaves normal page scroll untouched)
  useEffect(() => {
    const vp = inlineViewportRef.current;
    if (!vp || !svg) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const factor = Math.exp(-clamp(e.deltaY, -240, 240) * 0.008);
      setInlineSmooth(false);
      setInlineView((prev) => {
        const nextScale = clamp(prev.scale * factor, MIN_INLINE_SCALE, MAX_INLINE_SCALE);
        return nextScale <= 1
          ? { scale: nextScale, x: 0, y: 0 }
          : { ...prev, scale: nextScale };
      });
    };
    vp.addEventListener('wheel', onWheel, { passive: false });
    return () => vp.removeEventListener('wheel', onWheel);
  }, [svg]);

  // Auto-fit & center on fullscreen modal open + window resize
  useIsomorphicLayoutEffect(() => {
    if (!expanded || !svg) return;
    setModalSmooth(false);
    setModalView(computeFitView());
    const onResize = () => {
      setModalSmooth(false);
      setModalView(computeFitView());
    };
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, [expanded, svg, computeFitView]);

  // Body scroll lock while fullscreen modal is open
  useEffect(() => {
    if (!expanded) return;
    const prevOverflow = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    return () => {
      document.body.style.overflow = prevOverflow;
    };
  }, [expanded]);

  // Keyboard shortcuts while fullscreen modal is open
  useEffect(() => {
    if (!expanded) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setExpanded(false);
      } else if (e.key === '+' || e.key === '=') {
        e.preventDefault();
        zoomModalAroundCenter(1.25);
      } else if (e.key === '-' || e.key === '_') {
        e.preventDefault();
        zoomModalAroundCenter(0.8);
      } else if (e.key === '0') {
        e.preventDefault();
        resetModalToFit(true);
      } else if (e.key === '1') {
        e.preventDefault();
        setModalScaleCentered(1, true);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [expanded, zoomModalAroundCenter, resetModalToFit, setModalScaleCentered]);

  // Cursor-anchored wheel & trackpad pinch zoom inside fullscreen modal
  useEffect(() => {
    if (!expanded || !svg) return;
    const vp = modalViewportRef.current;
    if (!vp) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = vp.getBoundingClientRect();
      const cx = e.clientX - rect.left;
      const cy = e.clientY - rect.top;
      const intensity = e.ctrlKey ? 0.01 : 0.0018;
      const factor = Math.exp(-clamp(e.deltaY, -240, 240) * intensity);
      setModalSmooth(false);
      setModalView((prev) => {
        const nextScale = clamp(prev.scale * factor, MIN_MODAL_SCALE, MAX_MODAL_SCALE);
        const ratio = nextScale / prev.scale;
        return {
          scale: nextScale,
          x: cx - (cx - prev.x) * ratio,
          y: cy - (cy - prev.y) * ratio,
        };
      });
    };
    vp.addEventListener('wheel', onWheel, { passive: false });
    return () => vp.removeEventListener('wheel', onWheel);
  }, [expanded, svg]);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(code);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1800);
  };

  // Inline viewport interactions
  const zoomInlineBy = (factor: number) => {
    setInlineSmooth(true);
    setInlineView((prev) => {
      const nextScale = clamp(prev.scale * factor, MIN_INLINE_SCALE, MAX_INLINE_SCALE);
      return nextScale <= 1
        ? { scale: nextScale, x: 0, y: 0 }
        : { ...prev, scale: nextScale };
    });
  };

  const resetInlineZoom = () => {
    setInlineSmooth(true);
    setInlineView({ scale: 1, x: 0, y: 0 });
  };

  const handleInlinePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!isInlineTransformed) return;
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setInlineSmooth(false);
    setInlineDragging(true);
    inlineDragRef.current = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      origX: inlineView.x,
      origY: inlineView.y,
    };
  };

  const handleInlinePointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = inlineDragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    const dx = e.clientX - drag.startX;
    const dy = e.clientY - drag.startY;
    setInlineView((prev) => ({
      ...prev,
      x: drag.origX + dx,
      y: drag.origY + dy,
    }));
  };

  const handleInlinePointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = inlineDragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    inlineDragRef.current = null;
    setInlineDragging(false);
  };

  const handleInlineDoubleClick = () => {
    if (!svg) return;
    setInlineSmooth(true);
    if (isInlineTransformed) {
      setInlineView({ scale: 1, x: 0, y: 0 });
    } else {
      setInlineView({ scale: 1.75, x: 0, y: 0 });
    }
  };

  // Fullscreen modal pointer interactions (drag-to-pan & 2-finger pinch-to-zoom)
  const handleModalPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    pointersRef.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    setModalSmooth(false);
    const cur = modalViewRef.current;

    if (pointersRef.current.size === 1) {
      modalDragRef.current = {
        pointerId: e.pointerId,
        startX: e.clientX,
        startY: e.clientY,
        origX: cur.x,
        origY: cur.y,
      };
      modalPinchRef.current = null;
      setModalDragging(true);
    } else if (pointersRef.current.size === 2) {
      const [p1, p2] = [...pointersRef.current.values()];
      const rect = e.currentTarget.getBoundingClientRect();
      modalPinchRef.current = {
        dist: Math.hypot(p2.x - p1.x, p2.y - p1.y) || 1,
        midX: (p1.x + p2.x) / 2 - rect.left,
        midY: (p1.y + p2.y) / 2 - rect.top,
        scale: cur.scale,
        x: cur.x,
        y: cur.y,
      };
      modalDragRef.current = null;
      setModalDragging(true);
    }
  };

  const handleModalPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!pointersRef.current.has(e.pointerId)) return;
    pointersRef.current.set(e.pointerId, { x: e.clientX, y: e.clientY });

    if (pointersRef.current.size === 2 && modalPinchRef.current) {
      const [p1, p2] = [...pointersRef.current.values()];
      const rect = e.currentTarget.getBoundingClientRect();
      const dist = Math.hypot(p2.x - p1.x, p2.y - p1.y) || 1;
      const midX = (p1.x + p2.x) / 2 - rect.left;
      const midY = (p1.y + p2.y) / 2 - rect.top;
      const pinch = modalPinchRef.current;
      const nextScale = clamp(
        pinch.scale * (dist / pinch.dist),
        MIN_MODAL_SCALE,
        MAX_MODAL_SCALE,
      );
      const ratio = nextScale / pinch.scale;
      setModalView({
        scale: nextScale,
        x: midX - (pinch.midX - pinch.x) * ratio,
        y: midY - (pinch.midY - pinch.y) * ratio,
      });
    } else if (
      modalDragRef.current &&
      modalDragRef.current.pointerId === e.pointerId &&
      pointersRef.current.size === 1
    ) {
      const drag = modalDragRef.current;
      const dx = e.clientX - drag.startX;
      const dy = e.clientY - drag.startY;
      setModalView((prev) => ({
        ...prev,
        x: drag.origX + dx,
        y: drag.origY + dy,
      }));
    }
  };

  const handleModalPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    pointersRef.current.delete(e.pointerId);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }

    if (pointersRef.current.size === 1) {
      const [[remainingId, pt]] = [...pointersRef.current.entries()];
      const cur = modalViewRef.current;
      modalDragRef.current = {
        pointerId: remainingId,
        startX: pt.x,
        startY: pt.y,
        origX: cur.x,
        origY: cur.y,
      };
      modalPinchRef.current = null;
    } else if (pointersRef.current.size === 0) {
      modalDragRef.current = null;
      modalPinchRef.current = null;
      setModalDragging(false);
    }
  };

  const handleModalDoubleClick = (e: ReactMouseEvent<HTMLDivElement>) => {
    const vp = modalViewportRef.current;
    if (!vp) return;
    const fit = computeFitView();
    const cur = modalViewRef.current;
    setModalSmooth(true);
    if (Math.abs(cur.scale - fit.scale) < 0.08) {
      const rect = vp.getBoundingClientRect();
      const cx = e.clientX - rect.left;
      const cy = e.clientY - rect.top;
      const nextScale = clamp(
        Math.max(1, fit.scale * 1.85),
        MIN_MODAL_SCALE,
        MAX_MODAL_SCALE,
      );
      const ratio = nextScale / cur.scale;
      setModalView({
        scale: nextScale,
        x: cx - (cx - cur.x) * ratio,
        y: cy - (cy - cur.y) * ratio,
      });
    } else {
      setModalView(fit);
    }
  };

  const handleToggleActualSize = () => {
    const fit = computeFitView();
    if (Math.abs(modalView.scale - 1) < 0.04) {
      setModalSmooth(true);
      setModalView(fit);
    } else {
      setModalScaleCentered(1, true);
    }
  };

  return (
    <div className="not-prose my-6 overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/60 px-3 py-1.5">
        <span className="font-mono text-[11px] font-medium uppercase tracking-wider text-[var(--subtle)]">
          mermaid
        </span>

        <div className="flex flex-wrap items-center gap-1">
          {svg ? (
            <>
              <div className="inline-flex items-center rounded-md border border-[var(--border)] bg-[var(--surface)]/80 p-0.5">
                <button
                  type="button"
                  onClick={() => zoomInlineBy(0.8)}
                  disabled={inlineScale <= MIN_INLINE_SCALE}
                  aria-label={t.labs.mermaid.zoomOutLabel}
                  className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded text-[var(--muted)] transition-colors hover:bg-[var(--chrome)] hover:text-[var(--fg)] disabled:cursor-not-allowed disabled:opacity-40"
                >
                  <ZoomOut className="h-3 w-3" aria-hidden="true" />
                </button>
                <button
                  type="button"
                  onClick={resetInlineZoom}
                  title={t.labs.mermaid.resetZoomLabel}
                  className="min-w-[2.9rem] cursor-pointer rounded px-1 py-0.5 text-center font-mono text-[11px] font-medium text-[var(--muted)] tabular-nums transition-colors hover:bg-[var(--chrome)] hover:text-[var(--fg)]"
                >
                  {Math.round(inlineScale * 100)}%
                </button>
                <button
                  type="button"
                  onClick={() => zoomInlineBy(1.25)}
                  disabled={inlineScale >= MAX_INLINE_SCALE}
                  aria-label={t.labs.mermaid.zoomInLabel}
                  className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded text-[var(--muted)] transition-colors hover:bg-[var(--chrome)] hover:text-[var(--fg)] disabled:cursor-not-allowed disabled:opacity-40"
                >
                  <ZoomIn className="h-3 w-3" aria-hidden="true" />
                </button>
              </div>
              <span className="mx-0.5 h-3.5 w-px bg-[var(--border)]" aria-hidden="true" />
            </>
          ) : null}

          <button
            type="button"
            onClick={handleCopy}
            className="inline-flex cursor-pointer items-center gap-1 rounded px-2 py-0.5 font-mono text-[11px] font-medium text-[var(--muted)] transition-colors hover:bg-[var(--surface)] hover:text-[var(--fg)]"
          >
            {copied ? (
              <>
                <Check className="h-3 w-3 text-[var(--ok)]" aria-hidden="true" />
                <span>{t.labs.mermaid.copiedLabel}</span>
              </>
            ) : (
              <>
                <Copy className="h-3 w-3" aria-hidden="true" />
                <span>{t.labs.mermaid.copyLabel}</span>
              </>
            )}
          </button>

          {svg ? (
            <button
              type="button"
              onClick={() => setExpanded(true)}
              aria-label={t.labs.mermaid.zoomLabel}
              className="inline-flex cursor-pointer items-center gap-1 rounded px-2 py-0.5 font-mono text-[11px] font-medium text-[var(--muted)] transition-colors hover:bg-[var(--surface)] hover:text-[var(--fg)]"
            >
              <Maximize2 className="h-3 w-3" aria-hidden="true" />
              <span>{t.labs.mermaid.zoomLabel}</span>
            </button>
          ) : null}
        </div>
      </div>

      {svg ? (
        <div
          ref={inlineViewportRef}
          onDoubleClick={handleInlineDoubleClick}
          onPointerDown={handleInlinePointerDown}
          onPointerMove={handleInlinePointerMove}
          onPointerUp={handleInlinePointerUp}
          onPointerCancel={handleInlinePointerUp}
          className={`p-4 ${
            isInlineTransformed
              ? `flex min-h-[260px] select-none touch-none items-center justify-center overflow-hidden ${
                  inlineDragging ? 'cursor-grabbing' : 'cursor-grab'
                }`
              : 'overflow-x-auto'
          }`}
        >
          <div
            className={`flex justify-center [&_svg]:h-auto [&_svg]:max-w-full ${
              isInlineTransformed ? 'pointer-events-none will-change-transform' : ''
            } ${inlineSmooth && !inlineDragging ? 'transition-transform duration-150 ease-out' : ''}`}
            style={
              isInlineTransformed
                ? {
                    transform: `translate3d(${inlineView.x}px, ${inlineView.y}px, 0) scale(${inlineView.scale})`,
                    transformOrigin: 'center center',
                  }
                : undefined
            }
            dangerouslySetInnerHTML={{ __html: svg }}
          />
        </div>
      ) : (
        <div className="overflow-x-auto p-4">
          <p className="mb-2 text-xs text-[var(--subtle)]">{t.labs.mermaid.errorLabel}</p>
          <pre className="m-0 overflow-x-auto font-mono text-[12.5px] leading-relaxed text-[var(--muted)]">
            <code>{code}</code>
          </pre>
        </div>
      )}

      {expanded && svg ? (
        <div
          className="rs-backdrop-in fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-3 backdrop-blur-xs sm:p-6"
          onPointerDown={(e) => {
            backdropPointerDownRef.current = e.target === e.currentTarget;
          }}
          onClick={(e) => {
            if (backdropPointerDownRef.current && e.target === e.currentTarget) {
              setExpanded(false);
            }
            backdropPointerDownRef.current = false;
          }}
          role="dialog"
          aria-modal="true"
          aria-label={t.labs.mermaid.zoomLabel}
        >
          <div
            className="rs-modal-in relative flex h-[88vh] w-full max-w-[94vw] flex-col overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/70 px-3.5 py-2 sm:px-4">
              <div className="flex items-center gap-3">
                <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--fg)]">
                  mermaid
                </span>
                <span className="hidden text-[11.5px] text-[var(--subtle)] sm:inline">
                  {t.labs.mermaid.panZoomHint}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                <div className="inline-flex items-center rounded-lg border border-[var(--border)] bg-[var(--surface)] p-0.5">
                  <button
                    type="button"
                    onClick={() => zoomModalAroundCenter(0.8)}
                    disabled={modalView.scale <= MIN_MODAL_SCALE}
                    aria-label={t.labs.mermaid.zoomOutLabel}
                    className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-[var(--muted)] transition-colors hover:bg-[var(--chrome)] hover:text-[var(--fg)] disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <ZoomOut className="h-3.5 w-3.5" aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    onClick={handleToggleActualSize}
                    title={t.labs.mermaid.actualSizeLabel}
                    className="min-w-[3.3rem] cursor-pointer rounded-md px-1.5 py-1 text-center font-mono text-[11.5px] font-medium text-[var(--fg)] tabular-nums transition-colors hover:bg-[var(--chrome)]"
                  >
                    {Math.round(modalView.scale * 100)}%
                  </button>
                  <button
                    type="button"
                    onClick={() => zoomModalAroundCenter(1.25)}
                    disabled={modalView.scale >= MAX_MODAL_SCALE}
                    aria-label={t.labs.mermaid.zoomInLabel}
                    className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-[var(--muted)] transition-colors hover:bg-[var(--chrome)] hover:text-[var(--fg)] disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <ZoomIn className="h-3.5 w-3.5" aria-hidden="true" />
                  </button>
                </div>

                <button
                  type="button"
                  onClick={() => resetModalToFit(true)}
                  className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 font-mono text-[11.5px] font-medium text-[var(--muted)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg)]"
                >
                  <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t.labs.mermaid.resetZoomLabel}</span>
                </button>

                <button
                  type="button"
                  onClick={handleCopy}
                  className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 font-mono text-[11.5px] font-medium text-[var(--muted)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg)]"
                >
                  {copied ? (
                    <>
                      <Check className="h-3.5 w-3.5 text-[var(--ok)]" aria-hidden="true" />
                      <span className="text-[var(--ok)]">{t.labs.mermaid.copiedLabel}</span>
                    </>
                  ) : (
                    <>
                      <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                      <span>{t.labs.mermaid.copyLabel}</span>
                    </>
                  )}
                </button>

                <button
                  type="button"
                  onClick={() => setExpanded(false)}
                  aria-label={t.labs.mermaid.closeLabel}
                  className="inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg border border-[var(--border)] bg-[var(--surface)] text-[var(--fg)] transition-colors hover:border-[var(--brand-line)] hover:text-[var(--brand)]"
                >
                  <X className="h-4 w-4" aria-hidden="true" />
                </button>
              </div>
            </div>

            <div
              ref={modalViewportRef}
              onPointerDown={handleModalPointerDown}
              onPointerMove={handleModalPointerMove}
              onPointerUp={handleModalPointerUp}
              onPointerCancel={handleModalPointerUp}
              onDoubleClick={handleModalDoubleClick}
              className={`rs-stage-canvas relative flex-1 select-none touch-none overflow-hidden ${
                modalDragging ? 'cursor-grabbing' : 'cursor-grab'
              }`}
            >
              <div
                className={`pointer-events-none will-change-transform [&_svg]:block [&_svg]:h-full [&_svg]:w-full [&_svg]:max-w-none ${
                  modalSmooth && !modalDragging ? 'transition-transform duration-150 ease-out' : ''
                }`}
                style={{
                  width: `${dims.width}px`,
                  height: `${dims.height}px`,
                  transform: `translate3d(${modalView.x}px, ${modalView.y}px, 0) scale(${modalView.scale})`,
                  transformOrigin: '0 0',
                }}
                dangerouslySetInnerHTML={{ __html: svg }}
              />
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
