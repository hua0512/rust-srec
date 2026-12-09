import { useEffect, useMemo, useRef, useState } from 'react';
import type { CSSProperties } from 'react';
import { Eye, Layers, Terminal } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Badge } from '@/components/ui/badge';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { cn } from '@/lib/utils';

type SceneMode = 'dark' | 'bright' | 'grid';
type ZoomMode = 'fit' | 'closeup' | 'collapsed';
type MotionMode = 'scroll' | 'freeze';
type OrientationMode = 'landscape' | 'portrait';
type ResolutionMode = 'match_aspect' | 'match_video' | 'fixed';

const MAX_CANVAS_DIM = 16384;

function resolveEffectiveResolutionMode(
  cfg: Record<string, unknown> | undefined,
): ResolutionMode {
  const mode = asNonEmptyString(cfg?.resolution_mode);
  if (mode === 'match_aspect' || mode === 'match_video' || mode === 'fixed') {
    return mode;
  }
  const hasExplicitDims =
    asFiniteNumber(cfg?.width) !== undefined ||
    asFiniteNumber(cfg?.height) !== undefined;
  return hasExplicitDims ? 'fixed' : 'match_aspect';
}

function resolvePreviewCanvas(
  cfg: Record<string, unknown> | undefined,
  orientation: OrientationMode,
): { resolutionMode: ResolutionMode; canvasW: number; canvasH: number } {
  const resolutionMode = resolveEffectiveResolutionMode(cfg);
  const rawW = asFiniteNumber(cfg?.width);
  const rawH = asFiniteNumber(cfg?.height);
  if (resolutionMode === 'fixed') {
    return {
      resolutionMode,
      canvasW: clamp(Math.round(rawW ?? 1920), 1, MAX_CANVAS_DIM),
      canvasH: clamp(Math.round(rawH ?? 1080), 1, MAX_CANVAS_DIM),
    };
  }
  const baselineShort = clamp(
    Math.round(
      rawW !== undefined && rawH !== undefined
        ? Math.min(rawW, rawH)
        : rawH !== undefined
          ? rawH
          : rawW !== undefined
            ? Math.min(rawW, 1080)
            : 1080,
    ),
    1,
    MAX_CANVAS_DIM,
  );
  const scaledLong = Math.round((baselineShort * 16) / 9);
  let shortDim = baselineShort;
  let longDim = scaledLong;
  if (scaledLong > MAX_CANVAS_DIM) {
    longDim = MAX_CANVAS_DIM;
    shortDim = clamp(Math.round((MAX_CANVAS_DIM * 9) / 16), 1, MAX_CANVAS_DIM);
  }
  return orientation === 'portrait'
    ? { resolutionMode, canvasW: shortDim, canvasH: longDim }
    : { resolutionMode, canvasW: longDim, canvasH: shortDim };
}

interface SampleDanmaku {
  id: string;
  kind: 'R2L' | 'L2R' | 'TOP' | 'BOTTOM' | 'SPECIAL';
  user: string;
  text: string;
  rawSize: number;
  colorHex: string;
  isColor: boolean;
  isRepeat?: boolean;
  phase: number;
}

const SAMPLE_DANMAKU: readonly SampleDanmaku[] = [
  {
    id: 'r1',
    kind: 'R2L',
    user: '野生课代表',
    text: '前方高能预警！！名场面来了',
    rawSize: 25,
    colorHex: '#FFFFFF',
    isColor: false,
    phase: 0.24,
  },
  {
    id: 'r2',
    kind: 'R2L',
    user: '夜猫子观众',
    text: '这波配合真的赏心悦目',
    rawSize: 25,
    colorHex: '#38BDF8',
    isColor: true,
    phase: 0.58,
  },
  {
    id: 'r3',
    kind: 'R2L',
    user: '弹幕打卡机',
    text: '2333333333',
    rawSize: 25,
    colorHex: '#FFFFFF',
    isColor: false,
    phase: 0.38,
  },
  {
    id: 'r4-repeat',
    kind: 'R2L',
    user: '复读机二号',
    text: '2333333333',
    rawSize: 25,
    colorHex: '#FFFFFF',
    isColor: false,
    isRepeat: true,
    phase: 0.46,
  },
  {
    id: 'r5-small',
    kind: 'R2L',
    user: '列文虎克',
    text: '小字号细节：注意看右下角走位',
    rawSize: 18,
    colorHex: '#FDE047',
    isColor: true,
    phase: 0.71,
  },
  {
    id: 'r6',
    kind: 'R2L',
    user: '录播组阿伟',
    text: '复盘下来刚才这波走位把对面闪现落点全都提前预判到了，细节拉满！',
    rawSize: 25,
    colorHex: '#FFFFFF',
    isColor: false,
    phase: 0.16,
  },
  {
    id: 'r7-pink',
    kind: 'R2L',
    user: '奶茶三分糖',
    text: '辛苦主播啦，早点休息~',
    rawSize: 25,
    colorHex: '#FB7185',
    isColor: true,
    phase: 0.82,
  },
  {
    id: 'l2r-1',
    kind: 'L2R',
    user: '逆向观光团',
    text: '← 逆向弹幕路过打个卡',
    rawSize: 25,
    colorHex: '#FFFFFF',
    isColor: false,
    phase: 0.44,
  },
  {
    id: 'top-1',
    kind: 'TOP',
    user: '空降指挥部',
    text: '【提示】本段高能持续 30 秒',
    rawSize: 25,
    colorHex: '#FACC15',
    isColor: true,
    phase: 0.5,
  },
  {
    id: 'bottom-1',
    kind: 'BOTTOM',
    user: '前排观众',
    text: '底部弹幕护体！！全员泪目',
    rawSize: 25,
    colorHex: '#FFFFFF',
    isColor: false,
    phase: 0.5,
  },
  {
    id: 'sp-1',
    kind: 'SPECIAL',
    user: '特效字幕君',
    text: '★ 高级定位弹幕 Mode 7 ★',
    rawSize: 28,
    colorHex: '#A78BFA',
    isColor: true,
    phase: 0.5,
  },
];

const KEYFRAMES_CSS = `
@keyframes srec-danmu-r2l {
  from { transform: translate3d(var(--srec-frame-w, 600px), 0, 0); }
  to { transform: translate3d(-105%, 0, 0); }
}
@keyframes srec-danmu-l2r {
  from { transform: translate3d(-105%, 0, 0); }
  to { transform: translate3d(var(--srec-frame-w, 600px), 0, 0); }
}
`;

function asFiniteNumber(val: unknown): number | undefined {
  if (typeof val === 'number' && Number.isFinite(val)) return val;
  if (typeof val === 'string' && val.trim() !== '') {
    const parsed = Number(val);
    if (Number.isFinite(parsed)) return parsed;
  }
  return undefined;
}

function asBool(val: unknown): boolean | undefined {
  return typeof val === 'boolean' ? val : undefined;
}

function asNonEmptyString(val: unknown): string | undefined {
  if (typeof val !== 'string') return undefined;
  const trimmed = val.trim();
  return trimmed.length > 0 ? trimmed : undefined;
}

function clamp(n: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, n));
}

function hexToRgba(hex: string, alpha: number): string {
  const clean = hex.replace('#', '');
  const r = Number.parseInt(clean.slice(0, 2), 16) || 255;
  const g = Number.parseInt(clean.slice(2, 4), 16) || 255;
  const b = Number.parseInt(clean.slice(4, 6), 16) || 255;
  return `rgba(${r}, ${g}, ${b}, ${clamp(alpha, 0, 1).toFixed(3)})`;
}

function buildCliPreview(
  cfg: Record<string, unknown> | undefined,
  orientation: OrientationMode,
): string {
  if (!cfg) return '(default settings)';
  const flags: string[] = [];
  const { resolutionMode, canvasW, canvasH } = resolvePreviewCanvas(
    cfg,
    orientation,
  );
  const hasExplicitDims =
    asFiniteNumber(cfg.width) !== undefined ||
    asFiniteNumber(cfg.height) !== undefined;
  if (resolutionMode !== 'fixed' || hasExplicitDims) {
    flags.push(`-r ${canvasW}x${canvasH}`);
  }
  const displayArea = asFiniteNumber(cfg.display_area);
  if (displayArea !== undefined) flags.push(`--displayarea ${displayArea}`);
  const scrollArea = asFiniteNumber(cfg.scroll_area);
  if (scrollArea !== undefined) flags.push(`--scrollarea ${scrollArea}`);
  const scrollTime = asFiniteNumber(cfg.scroll_time);
  if (scrollTime !== undefined) flags.push(`--scrolltime ${scrollTime}`);
  const scrollSpeed = asNonEmptyString(cfg.scroll_speed);
  if (scrollSpeed) flags.push(`--scroll-speed ${scrollSpeed}`);
  const fixTime = asFiniteNumber(cfg.fix_time);
  if (fixTime !== undefined) flags.push(`--fixtime ${fixTime}`);
  const density = asFiniteNumber(cfg.density);
  if (density !== undefined) flags.push(`-d ${Math.round(density)}`);
  const lineSpacing = asFiniteNumber(cfg.line_spacing);
  if (lineSpacing !== undefined) {
    flags.push(`--linespacing ${Math.round(lineSpacing)}`);
  }
  const topMargin = asFiniteNumber(cfg.top_margin);
  if (topMargin !== undefined) {
    flags.push(`--topmargin ${Math.round(topMargin)}`);
  }
  const bottomMargin = asFiniteNumber(cfg.bottom_margin);
  if (bottomMargin !== undefined) {
    flags.push(`--bottommargin ${Math.round(bottomMargin)}`);
  }
  const fontName = asNonEmptyString(cfg.font_name);
  if (fontName) flags.push(`-N "${fontName}"`);
  const fontSize = asFiniteNumber(cfg.font_size);
  if (fontSize !== undefined) flags.push(`-S ${Math.round(fontSize)}`);
  const fontSizeStrict = asBool(cfg.font_size_strict);
  if (fontSizeStrict !== undefined) {
    flags.push(`--fontsize-strict ${fontSizeStrict}`);
  }
  const fontSizeNorm = asBool(cfg.font_size_norm);
  if (fontSizeNorm !== undefined) {
    flags.push(`--font-size-norm ${fontSizeNorm}`);
  }
  const bold = asBool(cfg.bold);
  if (bold !== undefined) flags.push(`-B ${bold}`);
  const opacity = asFiniteNumber(cfg.opacity);
  if (opacity !== undefined) flags.push(`-O ${Math.round(opacity)}`);
  const outline = asFiniteNumber(cfg.outline);
  if (outline !== undefined) flags.push(`-L ${outline}`);
  const outlineBlur = asFiniteNumber(cfg.outline_blur);
  if (outlineBlur !== undefined) flags.push(`--outline-blur ${outlineBlur}`);
  const outlineOpacity = asFiniteNumber(cfg.outline_opacity);
  if (outlineOpacity !== undefined) {
    flags.push(`--outline-opacity ${Math.round(outlineOpacity)}`);
  }
  const shadow = asFiniteNumber(cfg.shadow);
  if (shadow !== undefined) flags.push(`-D ${shadow}`);
  if (Array.isArray(cfg.block_modes) && cfg.block_modes.length > 0) {
    flags.push(`-b ${cfg.block_modes.join('-')}`);
  }
  const showUsernames = asBool(cfg.show_usernames);
  if (showUsernames !== undefined) {
    flags.push(`--showusernames ${showUsernames}`);
  }
  const showMsgbox = asBool(cfg.show_msgbox);
  if (showMsgbox !== undefined) {
    flags.push(`--showmsgbox ${showMsgbox}`);
  }
  const msgboxFont = asFiniteNumber(cfg.msgbox_font_size);
  if (msgboxFont !== undefined) {
    flags.push(`--msgboxfontsize ${Math.round(msgboxFont)}`);
  }
  const giftMin = asFiniteNumber(cfg.gift_min_price);
  if (giftMin !== undefined) flags.push(`--giftminprice ${giftMin}`);
  if (Array.isArray(cfg.stat_modes) && cfg.stat_modes.length > 0) {
    flags.push(`--statmode ${cfg.stat_modes.join('-')}`);
  }
  return flags.length > 0 ? flags.join(' ') : '(default engine parameters)';
}

export interface DanmakuLivePreviewProps {
  config: Record<string, unknown> | undefined;
}

export function DanmakuLivePreview({ config }: DanmakuLivePreviewProps) {
  const { i18n } = useLingui();
  const prefersReducedMotion = usePrefersReducedMotion();
  const [scene, setScene] = useState<SceneMode>('dark');
  const [zoom, setZoom] = useState<ZoomMode>('fit');
  const [orientation, setOrientation] = useState<OrientationMode>('landscape');
  const [motionMode, setMotionMode] = useState<MotionMode>(() =>
    prefersReducedMotion ? 'freeze' : 'scroll',
  );
  const stageHostRef = useRef<HTMLDivElement | null>(null);
  const [hostWidth, setHostWidth] = useState<number>(620);

  useEffect(() => {
    if (prefersReducedMotion) {
      setMotionMode('freeze');
    }
  }, [prefersReducedMotion]);

  useEffect(() => {
    const el = stageHostRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const measure = () => {
      const w = el.clientWidth;
      if (w > 80) setHostWidth(w);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [zoom]);

  const parsed = useMemo(() => {
    const c = config ?? {};
    const { resolutionMode, canvasW, canvasH } = resolvePreviewCanvas(
      c,
      orientation,
    );
    const displayArea = clamp(asFiniteNumber(c.display_area) ?? 1.0, 0.05, 1.0);
    const scrollArea = clamp(asFiniteNumber(c.scroll_area) ?? 1.0, 0.05, 1.0);
    const scrollTime = clamp(asFiniteNumber(c.scroll_time) ?? 12.0, 1.5, 60.0);
    const scrollSpeed =
      asNonEmptyString(c.scroll_speed) === 'constant_duration'
        ? 'constant_duration'
        : 'bilibili_smooth';
    const density = Math.round(asFiniteNumber(c.density) ?? 0);
    const lineSpacing = clamp(
      Math.round(asFiniteNumber(c.line_spacing) ?? 0),
      -24,
      256,
    );
    const topMargin = clamp(
      Math.round(asFiniteNumber(c.top_margin) ?? 0),
      0,
      Math.floor(canvasH * 0.45),
    );
    const bottomMargin = clamp(
      Math.round(asFiniteNumber(c.bottom_margin) ?? 0),
      0,
      Math.floor(canvasH * 0.45),
    );
    const fontName = asNonEmptyString(c.font_name) ?? 'Microsoft YaHei';
    const fontSize = clamp(
      Math.round(asFiniteNumber(c.font_size) ?? 38),
      8,
      256,
    );
    const fontSizeStrict = asBool(c.font_size_strict) ?? false;
    const fontSizeNorm = asBool(c.font_size_norm) ?? false;
    const bold = asBool(c.bold) ?? false;
    const opacity = clamp(Math.round(asFiniteNumber(c.opacity) ?? 180), 1, 255);
    const outline = clamp(asFiniteNumber(c.outline) ?? 0.0, 0, 4);
    const outlineBlur = clamp(asFiniteNumber(c.outline_blur) ?? 0.0, 0, 4);
    const outlineOpacity = clamp(
      Math.round(asFiniteNumber(c.outline_opacity) ?? 255),
      0,
      255,
    );
    const shadow = clamp(asFiniteNumber(c.shadow) ?? 1.0, 0, 4);
    const blockSet = new Set<string>(
      Array.isArray(c.block_modes)
        ? c.block_modes.filter((v): v is string => typeof v === 'string')
        : [],
    );
    const showUsernames = asBool(c.show_usernames) ?? false;
    const showMsgbox = asBool(c.show_msgbox) ?? true;
    const msgboxFontSize = clamp(
      Math.round(asFiniteNumber(c.msgbox_font_size) ?? 38),
      12,
      160,
    );
    const giftMinPrice = Math.max(0, asFiniteNumber(c.gift_min_price) ?? 0);
    const statSet = new Set<string>(
      Array.isArray(c.stat_modes)
        ? c.stat_modes.filter((v): v is string => typeof v === 'string')
        : [],
    );

    return {
      resolutionMode,
      canvasW,
      canvasH,
      displayArea,
      scrollArea,
      scrollTime,
      scrollSpeed,
      density,
      lineSpacing,
      topMargin,
      bottomMargin,
      fontName,
      fontSize,
      fontSizeStrict,
      fontSizeNorm,
      bold,
      opacity,
      outline,
      outlineBlur,
      outlineOpacity,
      shadow,
      blockSet,
      showUsernames,
      showMsgbox,
      msgboxFontSize,
      giftMinPrice,
      statSet,
    };
  }, [config, orientation]);

  // Fill card width cleanly on 16:9 while still capping portrait / square canvases.
  const innerHostW = Math.max(200, hostWidth - 16);
  const maxStageH = 356;
  const aspect = parsed.canvasW / parsed.canvasH;
  const rawFrameH = Math.round(innerHostW / aspect);
  const frameH = clamp(rawFrameH, 180, maxStageH);
  const frameW = Math.min(innerHostW, Math.round(frameH * aspect));
  const baseScale = frameH / parsed.canvasH;
  const textZoom = zoom === 'closeup' ? 1.85 : 1.0;
  const textScale = baseScale * textZoom;

  const layout = useMemo(() => {
    const effectiveScrollRatio = Math.min(
      parsed.displayArea,
      parsed.scrollArea,
    );
    const usableScrollPx = Math.max(
      1,
      parsed.canvasH * effectiveScrollRatio -
        parsed.topMargin -
        parsed.bottomMargin,
    );
    const lanePitchCanvas = Math.max(10, parsed.fontSize + parsed.lineSpacing);
    const maxLanes = Math.max(1, Math.floor(usableScrollPx / lanePitchCanvas));

    let blockedCount = 0;
    const unblocked: SampleDanmaku[] = [];
    for (const item of SAMPLE_DANMAKU) {
      const blockedByKind = parsed.blockSet.has(item.kind);
      const blockedByColor = item.isColor && parsed.blockSet.has('COLOR');
      const blockedByRepeat =
        Boolean(item.isRepeat) && parsed.blockSet.has('REPEAT');
      if (blockedByKind || blockedByColor || blockedByRepeat) {
        blockedCount += 1;
        continue;
      }
      unblocked.push(item);
    }

    const capped =
      parsed.density > 0 ? unblocked.slice(0, parsed.density) : unblocked;

    const placedScrolling: Array<{
      item: SampleDanmaku;
      lane: number;
      overlapped: boolean;
    }> = [];
    let scrollIdx = 0;
    for (const item of capped) {
      if (item.kind !== 'R2L' && item.kind !== 'L2R') continue;
      if (parsed.density === -1 && scrollIdx >= maxLanes) {
        // Non-overlapping mode drops/defers overflow tracks when display_area is tight.
        continue;
      }
      const lane = scrollIdx % maxLanes;
      const overlapped = scrollIdx >= maxLanes;
      placedScrolling.push({ item, lane, overlapped });
      scrollIdx += 1;
    }

    const fixedTop = capped.filter((i) => i.kind === 'TOP');
    const fixedBottom = capped.filter((i) => i.kind === 'BOTTOM');
    const specials = capped.filter((i) => i.kind === 'SPECIAL');

    return {
      maxLanes,
      lanePitchCanvas,
      effectiveScrollRatio,
      blockedCount,
      placedScrolling,
      fixedTop,
      fixedBottom,
      specials,
    };
  }, [parsed]);

  const makeItemTextStyle = (item: SampleDanmaku): CSSProperties => {
    let effectiveCanvasFont = parsed.fontSize;
    if (!parsed.fontSizeStrict && item.rawSize !== 25) {
      const ratio = parsed.fontSizeNorm
        ? Math.sqrt(item.rawSize / 25)
        : item.rawSize / 25;
      effectiveCanvasFont = Math.round(parsed.fontSize * ratio);
    }
    const px = clamp(effectiveCanvasFont * textScale, 9, 68);
    const fillAlpha = parsed.opacity / 255;
    const strokeAlpha = parsed.outlineOpacity / 255;
    const strokePx = parsed.outline * textScale;
    const blurPx = parsed.outlineBlur * textScale * 2.2;
    const shadowPx = parsed.shadow * textScale;

    const shadows: string[] = [];
    if (strokePx > 0 && strokeAlpha > 0 && blurPx > 0) {
      const haloColor = `rgba(0, 0, 0, ${strokeAlpha.toFixed(3)})`;
      shadows.push(
        `0 0 ${blurPx.toFixed(1)}px ${haloColor}`,
        `0 0 ${(blurPx * 0.6).toFixed(1)}px ${haloColor}`,
      );
    }
    if (shadowPx > 0) {
      const shColor = `rgba(0, 0, 0, ${clamp(fillAlpha * 0.88, 0.15, 0.95).toFixed(3)})`;
      const d = Math.max(0.8, shadowPx).toFixed(1);
      shadows.push(`${d}px ${d}px ${(blurPx * 0.4).toFixed(1)}px ${shColor}`);
    }

    const escapedFont = parsed.fontName.replace(/"/g, '');
    const style: CSSProperties = {
      fontFamily: `"${escapedFont}", "Microsoft YaHei", "WenQuanYi Micro Hei", "Noto Sans CJK SC", sans-serif`,
      fontSize: `${px.toFixed(1)}px`,
      fontWeight: parsed.bold ? 700 : 400,
      lineHeight: 1.15,
      color: hexToRgba(item.colorHex, fillAlpha),
      textShadow: shadows.length > 0 ? shadows.join(', ') : 'none',
      paintOrder: 'stroke fill',
    };

    if (strokePx > 0 && strokeAlpha > 0) {
      style.WebkitTextStroke = `${Math.max(0.6, strokePx * 2).toFixed(2)}px rgba(0, 0, 0, ${strokeAlpha.toFixed(3)})`;
    }

    return style;
  };

  const cliPreview = useMemo(
    () => buildCliPreview(config, orientation),
    [config, orientation],
  );
  const isPaused = motionMode === 'freeze';
  const isAutoResolution = parsed.resolutionMode !== 'fixed';
  const isPortraitCanvas = parsed.canvasW < parsed.canvasH;
  const displayAreaPct = Math.round(parsed.displayArea * 100);
  const densitySummary =
    parsed.density === -1
      ? i18n._(msg`No overlap`)
      : parsed.density === 0
        ? i18n._(msg`Unlimited`)
        : i18n._(msg`Max ${parsed.density}`);

  return (
    <div className="sticky top-16 z-20 rounded-xl border border-border/70 bg-card/95 backdrop-blur-md shadow-md overflow-hidden">
      <style>{KEYFRAMES_CSS}</style>

      {/* Top Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5 border-b border-border/50 bg-muted/25">
        <div className="flex items-center gap-2 min-w-0">
          <Eye className="h-4 w-4 text-sky-500 shrink-0" />
          <span className="text-xs font-semibold tracking-tight text-foreground">
            <Trans>Live Stage Preview</Trans>
          </span>
          <Badge
            variant="secondary"
            className="text-[10px] h-5 px-1.5 font-mono font-normal"
          >
            {isAutoResolution ? (
              <Trans context="danmaku preview resolution">
                Auto · {parsed.canvasW}×{parsed.canvasH}
              </Trans>
            ) : (
              <>
                {parsed.canvasW}×{parsed.canvasH}
              </>
            )}
          </Badge>
          <Badge
            variant="outline"
            className="text-[10px] h-5 px-1.5 font-normal hidden sm:inline-flex"
          >
            <Trans>~{layout.maxLanes} lanes</Trans> · {densitySummary}
          </Badge>
          {layout.blockedCount > 0 && (
            <Badge
              variant="outline"
              className="text-[10px] h-5 px-1.5 font-normal border-amber-500/40 text-amber-600 dark:text-amber-400"
            >
              <Trans>{layout.blockedCount} sample filtered</Trans>
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {zoom !== 'collapsed' && (
            <>
              {isAutoResolution && (
                <Tabs
                  value={orientation}
                  onValueChange={(v) => setOrientation(v as OrientationMode)}
                >
                  <TabsList
                    aria-label={i18n._(msg`Preview orientation`)}
                    className="h-7 p-0.5 bg-background/70 border border-border/50"
                  >
                    <TabsTrigger
                      value="landscape"
                      className="h-6 px-2 text-[11px]"
                    >
                      <Trans context="danmaku preview orientation">16:9</Trans>
                    </TabsTrigger>
                    <TabsTrigger
                      value="portrait"
                      className="h-6 px-2 text-[11px]"
                    >
                      <Trans context="danmaku preview orientation">9:16</Trans>
                    </TabsTrigger>
                  </TabsList>
                </Tabs>
              )}

              <Tabs
                value={scene}
                onValueChange={(v) => setScene(v as SceneMode)}
              >
                <TabsList className="h-7 p-0.5 bg-background/70 border border-border/50">
                  <TabsTrigger value="dark" className="h-6 px-2 text-[11px]">
                    <Trans context="danmaku preview scene">Dark</Trans>
                  </TabsTrigger>
                  <TabsTrigger value="bright" className="h-6 px-2 text-[11px]">
                    <Trans context="danmaku preview scene">Bright</Trans>
                  </TabsTrigger>
                  <TabsTrigger value="grid" className="h-6 px-2 text-[11px]">
                    <Trans context="danmaku preview scene">Grid</Trans>
                  </TabsTrigger>
                </TabsList>
              </Tabs>

              <Tabs
                value={motionMode}
                onValueChange={(v) => setMotionMode(v as MotionMode)}
              >
                <TabsList className="h-7 p-0.5 bg-background/70 border border-border/50">
                  <TabsTrigger value="scroll" className="h-6 px-2 text-[11px]">
                    <Trans context="danmaku preview motion">Scroll</Trans>
                  </TabsTrigger>
                  <TabsTrigger value="freeze" className="h-6 px-2 text-[11px]">
                    <Trans context="danmaku preview motion">Freeze</Trans>
                  </TabsTrigger>
                </TabsList>
              </Tabs>
            </>
          )}

          <Tabs value={zoom} onValueChange={(v) => setZoom(v as ZoomMode)}>
            <TabsList className="h-7 p-0.5 bg-background/70 border border-border/50">
              <TabsTrigger value="fit" className="h-6 px-2 text-[11px]">
                <Trans context="danmaku preview zoom">1× Frame</Trans>
              </TabsTrigger>
              <TabsTrigger value="closeup" className="h-6 px-2 text-[11px]">
                <Trans context="danmaku preview zoom">2× Text</Trans>
              </TabsTrigger>
              <TabsTrigger value="collapsed" className="h-6 px-2 text-[11px]">
                <Trans context="danmaku preview zoom">Hide</Trans>
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </div>
      </div>

      {/* Stage Body */}
      {zoom !== 'collapsed' && (
        <>
          <div
            ref={stageHostRef}
            className="w-full bg-zinc-950/90 flex items-center justify-center p-2 select-none"
          >
            <div
              style={
                {
                  width: `${frameW}px`,
                  height: `${frameH}px`,
                  '--srec-frame-w': `${frameW}px`,
                } as CSSProperties
              }
              className={cn(
                'relative overflow-hidden rounded-lg border border-white/15 shadow-inner',
                scene === 'dark' &&
                  'bg-linear-to-br from-slate-900 via-indigo-950/90 to-zinc-900',
                scene === 'bright' &&
                  'bg-linear-to-br from-sky-200 via-amber-100 to-emerald-100',
                scene === 'grid' &&
                  'bg-[repeating-conic-gradient(#27272a_0%_25%,#3f3f46_0%_50%)] bg-size-[20px_20px]',
              )}
            >
              {/* Simulated Stream Background Accents */}
              {scene !== 'grid' && (
                <div
                  aria-hidden="true"
                  className="pointer-events-none absolute inset-0"
                >
                  <div
                    className={cn(
                      'absolute bottom-2 right-2.5 rounded px-1.5 py-0.5 text-[9px] font-semibold tracking-wider uppercase',
                      scene === 'bright'
                        ? 'bg-black/15 text-slate-800'
                        : 'bg-white/10 text-white/65',
                    )}
                  >
                    LIVE
                  </div>
                  {/* Simulated burned-in lower-third video caption */}
                  <div className="absolute inset-x-0 bottom-2 flex justify-center px-12">
                    <span
                      className={cn(
                        'rounded px-2.5 py-0.5 text-[11px] font-medium tracking-wide truncate max-w-[42%]',
                        scene === 'bright'
                          ? 'bg-slate-900/70 text-white'
                          : 'bg-black/60 text-zinc-200 border border-white/10',
                      )}
                    >
                      <Trans>
                        [Video Subtitle] What a clutch play right there!
                      </Trans>
                    </span>
                  </div>
                </div>
              )}

              {/* Display Area Boundary Guide (when < 100%) */}
              {parsed.displayArea < 0.999 && (
                <div
                  aria-hidden="true"
                  style={{ top: `${parsed.displayArea * 100}%` }}
                  className="pointer-events-none absolute inset-x-0 bottom-0 border-t border-dashed border-amber-400/75 bg-amber-500/5"
                >
                  <span className="absolute -top-4 right-2 rounded bg-amber-500/85 px-1.5 py-0.2 text-[9px] font-medium text-zinc-950">
                    <Trans>Display limit {displayAreaPct}%</Trans>
                  </span>
                </div>
              )}

              {/* Distinct Scroll Area Boundary Guide (when scroll_area < display_area) */}
              {parsed.scrollArea < parsed.displayArea - 0.01 && (
                <div
                  aria-hidden="true"
                  style={{ top: `${parsed.scrollArea * 100}%` }}
                  className="pointer-events-none absolute inset-x-0 border-t border-dotted border-sky-400/70"
                >
                  <span className="absolute -top-4 left-2 rounded bg-sky-500/80 px-1.5 py-0.2 text-[9px] font-medium text-zinc-950">
                    <Trans>Scroll {Math.round(parsed.scrollArea * 100)}%</Trans>
                  </span>
                </div>
              )}

              {/* Top & Bottom Fixed Danmaku */}
              {layout.fixedTop.map((item, idx) => {
                const pitchPx = layout.lanePitchCanvas * textScale;
                const topPx = parsed.topMargin * baseScale + idx * pitchPx + 2;
                return (
                  <div
                    key={item.id}
                    style={{
                      ...makeItemTextStyle(item),
                      top: `${topPx.toFixed(1)}px`,
                    }}
                    className="pointer-events-none absolute inset-x-0 text-center whitespace-nowrap"
                  >
                    {parsed.showUsernames
                      ? `${item.user}: ${item.text}`
                      : item.text}
                  </div>
                );
              })}

              {layout.fixedBottom.map((item, idx) => {
                const pitchPx = layout.lanePitchCanvas * textScale;
                const areaBottomPx = frameH * parsed.displayArea;
                const bottomOffsetPx =
                  frameH -
                  areaBottomPx +
                  parsed.bottomMargin * baseScale +
                  idx * pitchPx +
                  4;
                return (
                  <div
                    key={item.id}
                    style={{
                      ...makeItemTextStyle(item),
                      bottom: `${bottomOffsetPx.toFixed(1)}px`,
                    }}
                    className="pointer-events-none absolute inset-x-0 text-center whitespace-nowrap"
                  >
                    {parsed.showUsernames
                      ? `${item.user}: ${item.text}`
                      : item.text}
                  </div>
                );
              })}

              {/* Scrolling R2L / L2R Danmaku */}
              {layout.placedScrolling.map(({ item, lane, overlapped }) => {
                const pitchPx = layout.lanePitchCanvas * textScale;
                const topPx =
                  parsed.topMargin * baseScale +
                  lane * pitchPx +
                  (overlapped ? pitchPx * 0.35 : 0) +
                  3;
                const animName =
                  item.kind === 'L2R' ? 'srec-danmu-l2r' : 'srec-danmu-r2l';
                const renderedText = parsed.showUsernames
                  ? `${item.user}: ${item.text}`
                  : item.text;
                // Mirror `ScrollSpeedMode::BilibiliSmooth`: `D = T * ((W + w) / (W + 8 * font))^0.65`
                const approxTextW =
                  renderedText.length * parsed.fontSize * 0.85;
                const refDist = parsed.canvasW + 8 * parsed.fontSize;
                const itemDuration =
                  parsed.scrollSpeed === 'constant_duration'
                    ? parsed.scrollTime
                    : parsed.scrollTime *
                      Math.pow(
                        (parsed.canvasW + approxTextW) / Math.max(1, refDist),
                        0.65,
                      );
                return (
                  <div
                    key={item.id}
                    style={{
                      ...makeItemTextStyle(item),
                      top: `${topPx.toFixed(1)}px`,
                      left: 0,
                      animationName: animName,
                      animationDuration: `${itemDuration.toFixed(2)}s`,
                      animationTimingFunction: 'linear',
                      animationIterationCount: 'infinite',
                      animationDelay: `-${(item.phase * itemDuration).toFixed(2)}s`,
                      animationPlayState: isPaused ? 'paused' : 'running',
                      willChange: 'transform',
                    }}
                    className="pointer-events-none absolute whitespace-nowrap"
                  >
                    {renderedText}
                  </div>
                );
              })}

              {/* Mode-7 Special Danmaku */}
              {layout.specials.map((item) => (
                <div
                  key={item.id}
                  style={{
                    ...makeItemTextStyle(item),
                    right: '14px',
                    top: '44%',
                    transform: 'rotate(-5deg)',
                  }}
                  className="pointer-events-none absolute whitespace-nowrap"
                >
                  {item.text}
                </div>
              ))}

              {/* Paid Message Box (SuperChat, Guard, Gift) in Bottom-Left */}
              {parsed.showMsgbox && (
                <div
                  style={{
                    fontSize: `${clamp(parsed.msgboxFontSize * baseScale * 0.78, 8.5, 14).toFixed(1)}px`,
                  }}
                  className={cn(
                    'pointer-events-none absolute left-2.5 bottom-2.5 flex flex-col gap-1',
                    isPortraitCanvas ? 'max-w-[42%]' : 'max-w-[27%]',
                  )}
                >
                  {parsed.giftMinPrice <= 9.9 && (
                    <div className="rounded-md bg-black/65 px-2 py-0.5 text-amber-200 backdrop-blur-[1px] border border-white/10 truncate">
                      泡泡茶壶 <span className="text-white/80">投喂</span>{' '}
                      牛哇牛哇 ×5 <span className="text-amber-400">(¥9.9)</span>
                    </div>
                  )}
                  <div className="rounded-md bg-violet-950/85 px-2 py-0.5 text-violet-100 border border-violet-400/35 truncate">
                    ⚓ 深海潜航员 开通了 <strong>舰长</strong>
                  </div>
                  <div className="rounded-md overflow-hidden border border-sky-400/40 shadow-sm">
                    <div className="flex items-center justify-between gap-2 bg-sky-700/90 px-2 py-0.5 text-white font-semibold">
                      <span className="truncate">星河旅人</span>
                      <span>¥50</span>
                    </div>
                    <div className="bg-sky-950/90 px-2 py-1 text-sky-50 leading-snug truncate">
                      辛苦主播啦！点杯热奶茶~
                    </div>
                  </div>
                </div>
              )}

              {/* Statistics Overlay: Table + Histogram */}
              {(parsed.statSet.has('TABLE') ||
                parsed.statSet.has('HISTOGRAM')) && (
                <div className="pointer-events-none absolute right-2.5 bottom-9 flex flex-col items-end gap-1.5">
                  {parsed.statSet.has('TABLE') && (
                    <div className="rounded bg-black/70 border border-white/15 px-2 py-1 text-[9px] text-zinc-100 font-mono leading-tight">
                      <div className="text-sky-300 font-semibold mb-0.5">
                        STAT TABLE
                      </div>
                      <div>Scroll: 4,612 · Fixed: 256</div>
                      <div>Blocked: {layout.blockedCount * 42} · SC: 18</div>
                    </div>
                  )}
                  {parsed.statSet.has('HISTOGRAM') && (
                    <div className="rounded bg-black/70 border border-white/15 px-2 py-1">
                      <div className="text-[8px] font-mono text-emerald-300 mb-0.5">
                        DENSITY HISTOGRAM
                      </div>
                      <svg
                        width="116"
                        height="28"
                        viewBox="0 0 116 28"
                        className="block"
                      >
                        <path
                          d="M0,27 L0,21 L14,18 L28,22 L42,9 L56,4 L70,13 L84,7 L98,16 L116,12 L116,27 Z"
                          fill="rgba(52, 211, 153, 0.35)"
                          stroke="rgba(52, 211, 153, 0.9)"
                          strokeWidth="1.2"
                        />
                      </svg>
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>

          {/* Equivalent CLI Flags Footer */}
          <div className="flex items-center gap-2 px-3.5 py-1.5 border-t border-border/40 bg-muted/20 text-[11px] text-muted-foreground">
            <Terminal className="h-3.5 w-3.5 shrink-0 text-muted-foreground/70" />
            <code className="font-mono truncate flex-1">{cliPreview}</code>
            <span className="hidden sm:inline-flex items-center gap-1 shrink-0 text-[10px] text-muted-foreground/75">
              <Layers className="h-3 w-3" />
              {parsed.fontName} · {parsed.fontSize}px
            </span>
          </div>
        </>
      )}
    </div>
  );
}
