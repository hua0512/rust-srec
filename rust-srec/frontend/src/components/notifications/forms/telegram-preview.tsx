import { useState } from 'react';
import { useFormContext, useWatch } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  BellOff,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  Hash,
  Radio,
  Sparkles,
} from 'lucide-react';
import { cn } from '@/lib/utils';
import type { TelegramMessageStyle } from '@/api/schemas/notifications';

type PreviewScenario = 'live' | 'completed' | 'alert';
type LivePhase = 'live' | 'recording' | 'archived';

interface TelegramPreviewSettings {
  style?: TelegramMessageStyle;
  locale?: string;
  session_live_card?: boolean;
  send_cover_photo?: boolean;
  show_action_buttons?: boolean;
  silent_below_priority?: number | 'none' | null;
  message_thread_id?: number | string | null;
  topic_routes?: {
    stream?: number | string | null;
    download?: number | string | null;
    pipeline?: number | string | null;
    system?: number | string | null;
  };
}

function parseTopicId(
  value: number | string | null | undefined,
): number | null {
  if (value === null || value === undefined || value === '') return null;
  const num = typeof value === 'number' ? value : Number(String(value).trim());
  return Number.isInteger(num) && num > 0 ? num : null;
}

function isSilentFor(
  priority: number,
  threshold: number | 'none' | null | undefined,
): boolean {
  if (threshold === 'none' || threshold === null) return false;
  const limit = typeof threshold === 'number' ? threshold : 5;
  return priority < limit;
}

export function TelegramPreview() {
  const { i18n } = useLingui();
  const form = useFormContext();
  const [scenario, setScenario] = useState<PreviewScenario>('live');
  const [livePhase, setLivePhase] = useState<LivePhase>('recording');
  const [detailsOpen, setDetailsOpen] = useState(false);

  const settings = (useWatch({
    control: form.control,
    name: 'settings',
  }) ?? {}) as TelegramPreviewSettings;

  const style: TelegramMessageStyle = settings.style ?? 'card';
  const sessionLiveCard = settings.session_live_card ?? true;
  const sendCoverPhoto = settings.send_cover_photo ?? true;
  const showActionButtons = settings.show_action_buttons ?? true;
  const effectiveLocale = settings.locale || i18n.locale || 'en';
  const isZh = effectiveLocale.toLowerCase().startsWith('zh');

  const samplePriority =
    scenario === 'alert'
      ? 10
      : scenario === 'completed'
        ? 5
        : livePhase === 'archived'
          ? 2
          : 5;
  const silent = isSilentFor(samplePriority, settings.silent_below_priority);

  const defaultTopic = parseTopicId(settings.message_thread_id);
  const resolvedTopic =
    scenario === 'live'
      ? (parseTopicId(settings.topic_routes?.stream) ?? defaultTopic)
      : scenario === 'completed'
        ? (parseTopicId(settings.topic_routes?.download) ?? defaultTopic)
        : (parseTopicId(settings.topic_routes?.system) ?? defaultTopic);

  const isPlain = style === 'plain';
  const isCompact = style === 'compact';
  const showCover = scenario === 'live' && sendCoverPhoto;

  const buttons = (() => {
    if (!showActionButtons) return [];
    if (scenario === 'live') {
      const showRoom = !sessionLiveCard || livePhase !== 'archived';
      return [
        ...(showRoom
          ? [{ icon: '🔴', label: isZh ? '打开直播间' : 'Open stream' }]
          : []),
        { icon: '📺', label: isZh ? '查看录播' : 'View recording' },
      ];
    }
    if (scenario === 'completed') {
      return [{ icon: '📺', label: isZh ? '查看录播' : 'View recording' }];
    }
    return [{ icon: '🩺', label: isZh ? '系统健康' : 'System health' }];
  })();

  const codeClass = isPlain
    ? ''
    : 'rounded bg-sky-500/12 px-1 py-0.5 font-mono text-[11px] text-sky-700 dark:bg-sky-400/15 dark:text-sky-300';

  const quoteClass = isPlain
    ? 'text-muted-foreground'
    : 'border-l-2 border-sky-500/80 bg-sky-500/6 px-2.5 py-1.5 rounded-r-md';

  return (
    <div className="flex flex-col gap-3 rounded-xl border bg-muted/30 p-3.5">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-xs font-semibold text-foreground">
          <Sparkles className="h-3.5 w-3.5 text-sky-500" />
          <Trans>Live preview</Trans>
        </div>
        <div className="flex items-center gap-1.5">
          {resolvedTopic !== null && (
            <span className="inline-flex items-center gap-0.5 rounded-full border bg-background px-2 py-0.5 font-mono text-[10px] text-muted-foreground">
              <Hash className="h-2.5 w-2.5" />
              {resolvedTopic}
            </span>
          )}
          {silent && (
            <span className="inline-flex items-center gap-1 rounded-full border border-amber-500/30 bg-amber-500/10 px-2 py-0.5 text-[10px] font-medium text-amber-700 dark:text-amber-300">
              <BellOff className="h-2.5 w-2.5" />
              <Trans>Silent</Trans>
            </span>
          )}
        </div>
      </div>

      {/* Scenario Tabs */}
      <div className="grid grid-cols-3 gap-1 rounded-lg bg-muted/70 p-1 text-xs">
        {(
          [
            { id: 'live', label: <Trans>Live</Trans> },
            { id: 'completed', label: <Trans>Recorded</Trans> },
            { id: 'alert', label: <Trans>Alert</Trans> },
          ] as const
        ).map((tab) => (
          <button
            key={tab.id}
            type="button"
            onClick={() => setScenario(tab.id)}
            className={cn(
              'rounded-md px-2 py-1 font-medium transition-colors',
              scenario === tab.id
                ? 'bg-background text-foreground shadow-xs'
                : 'text-muted-foreground hover:text-foreground',
            )}
          >
            {tab.label}
          </button>
        ))}
      </div>

      {/* Live Card Stage Selector */}
      {scenario === 'live' && sessionLiveCard && (
        <div className="flex items-center justify-between gap-2 rounded-lg border border-dashed bg-background/60 px-2.5 py-1.5 text-[11px]">
          <span className="text-muted-foreground">
            <Trans>Card stage</Trans>
          </span>
          <div className="flex items-center gap-1">
            {(
              [
                { id: 'live', label: <Trans>Online</Trans> },
                { id: 'recording', label: <Trans>Recording</Trans> },
                { id: 'archived', label: <Trans>Archived</Trans> },
              ] as const
            ).map((stage) => (
              <button
                key={stage.id}
                type="button"
                onClick={() => setLivePhase(stage.id)}
                className={cn(
                  'rounded px-1.5 py-0.5 font-medium transition-colors',
                  livePhase === stage.id
                    ? 'bg-sky-500/15 text-sky-700 dark:text-sky-300'
                    : 'text-muted-foreground hover:text-foreground',
                )}
              >
                {stage.label}
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Simulated Telegram Chat Canvas */}
      <div className="rounded-xl border border-sky-500/15 bg-gradient-to-b from-slate-100/90 to-sky-50/70 p-3 dark:from-slate-900/90 dark:to-slate-950/90">
        <div className="mb-2 flex items-center gap-2 text-[11px] text-muted-foreground">
          <span className="flex h-5 w-5 items-center justify-center rounded-full bg-sky-500 text-[10px] font-bold text-white">
            S
          </span>
          <span className="font-semibold text-foreground">rust-srec bot</span>
          <span className="ml-auto font-mono text-[10px] opacity-70">
            {isZh ? 'zh-CN' : 'en'}
          </span>
        </div>

        {/* Message Bubble */}
        <div className="overflow-hidden rounded-2xl rounded-tl-sm border bg-card text-[12.5px] leading-relaxed text-card-foreground shadow-sm">
          {showCover && (
            <div className="relative flex aspect-video w-full flex-col justify-between bg-gradient-to-br from-rose-500/90 via-fuchsia-600/85 to-indigo-700/90 p-3 text-white">
              <div className="flex items-center justify-between">
                <span className="inline-flex items-center gap-1 rounded-full bg-black/45 px-2 py-0.5 text-[10px] font-semibold backdrop-blur-xs">
                  <Radio className="h-2.5 w-2.5 text-rose-300" />
                  {livePhase === 'archived' && sessionLiveCard
                    ? isZh
                      ? '封面归档'
                      : 'COVER'
                    : 'LIVE · 1080p60'}
                </span>
                <span className="rounded bg-black/35 px-1.5 py-0.5 font-mono text-[10px]">
                  bilibili
                </span>
              </div>
              <div>
                <div className="text-xs font-bold drop-shadow-xs">
                  {isZh
                    ? '今晚冲分上大师 · 直播间封面'
                    : 'Late Night Ranked Grind'}
                </div>
                <div className="text-[10px] text-white/80">
                  {isZh ? '英雄联盟' : 'League of Legends'}
                </div>
              </div>
            </div>
          )}

          <div className="space-y-2 p-3">
            {scenario === 'live' && (
              <LiveScenarioBody
                isZh={isZh}
                isPlain={isPlain}
                isCompact={isCompact}
                sessionLiveCard={sessionLiveCard}
                livePhase={livePhase}
                codeClass={codeClass}
                quoteClass={quoteClass}
              />
            )}

            {scenario === 'completed' && (
              <CompletedScenarioBody
                isZh={isZh}
                isPlain={isPlain}
                isCompact={isCompact}
                codeClass={codeClass}
              />
            )}

            {scenario === 'alert' && (
              <AlertScenarioBody
                isZh={isZh}
                isPlain={isPlain}
                isCompact={isCompact}
                detailsOpen={detailsOpen}
                onToggleDetails={() => setDetailsOpen((open) => !open)}
                codeClass={codeClass}
                quoteClass={quoteClass}
              />
            )}
          </div>
        </div>

        {/* Inline Keyboard Buttons */}
        {buttons.length > 0 && (
          <div
            className={cn(
              'mt-1.5 grid gap-1.5',
              buttons.length > 1 ? 'grid-cols-2' : 'grid-cols-1',
            )}
          >
            {buttons.map((btn, idx) => (
              <div
                key={idx}
                className="flex items-center justify-center gap-1.5 rounded-xl border border-sky-500/20 bg-background/85 px-2.5 py-1.5 text-[11px] font-medium text-foreground shadow-2xs backdrop-blur-xs"
              >
                <span>{btn.icon}</span>
                <span className="truncate">{btn.label}</span>
                <ExternalLink className="h-2.5 w-2.5 shrink-0 opacity-50" />
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function LiveScenarioBody({
  isZh,
  isPlain,
  isCompact,
  sessionLiveCard,
  livePhase,
  codeClass,
  quoteClass,
}: {
  isZh: boolean;
  isPlain: boolean;
  isCompact: boolean;
  sessionLiveCard: boolean;
  livePhase: LivePhase;
  codeClass: string;
  quoteClass: string;
}) {
  const streamer = isZh ? '星川' : 'Hoshikawa';
  const title = isZh ? '今晚冲分上大师' : 'Late Night Ranked Grind';
  const category = isZh ? '英雄联盟' : 'League of Legends';

  if (sessionLiveCard) {
    const icon = livePhase === 'archived' ? '✅' : '🔴';
    const phaseLabel =
      livePhase === 'live'
        ? isZh
          ? '正在直播'
          : 'Live'
        : livePhase === 'recording'
          ? isZh
            ? '正在录制'
            : 'Recording'
          : isZh
            ? '已归档'
            : 'Archived';

    return (
      <>
        <div className={cn(!isPlain && 'font-semibold')}>
          {icon} {streamer} · {phaseLabel}
        </div>
        {isCompact ? (
          <>
            <div className="text-muted-foreground">{title}</div>
            {livePhase !== 'live' && (
              <div>
                <span className={codeClass}>
                  {livePhase === 'archived'
                    ? '2h 14m · 3.42 GB · #2'
                    : '00:42:10 · #1'}
                </span>
              </div>
            )}
          </>
        ) : (
          <>
            <div className={quoteClass}>
              <div className={cn(!isPlain && 'font-semibold')}>{title}</div>
              <div className="text-[11px] text-muted-foreground">
                {category} · bilibili
              </div>
            </div>
            {livePhase !== 'live' && (
              <div className="space-y-1 text-[11.5px]">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span>
                    ⏱{' '}
                    <span className={codeClass}>
                      {livePhase === 'archived' ? '2h 14m' : '42m 10s'}
                    </span>
                  </span>
                  {livePhase === 'archived' && (
                    <span>
                      · 📦 <span className={codeClass}>3.42 GB</span>
                    </span>
                  )}
                  <span>
                    · 🎞{' '}
                    <span className={codeClass}>
                      {livePhase === 'archived'
                        ? isZh
                          ? '2 段'
                          : '2 segs'
                        : isZh
                          ? '1 段'
                          : '1 segs'}
                    </span>
                  </span>
                </div>
                {livePhase === 'archived' && (
                  <div>
                    ⚙️{' '}
                    <span className={cn(!isPlain && 'font-semibold')}>
                      {isZh ? '处理进度' : 'Progress'}
                    </span>
                    {isZh ? '：' : ': '}
                    <span className={codeClass}>
                      {isZh
                        ? '✓ 录制 · ✓ remux · ✓ rclone'
                        : '✓ Recording · ✓ remux · ✓ rclone'}
                    </span>
                  </div>
                )}
              </div>
            )}
          </>
        )}
        <div className="pt-0.5 text-[11px] text-muted-foreground">
          <span className={codeClass}>
            {livePhase === 'archived' ? '22:15:04' : '20:00:12'}
          </span>{' '}
          · <span className={codeClass}>#9f2a4c18</span> ·{' '}
          <span className={cn(!isPlain && 'text-sky-600 dark:text-sky-400')}>
            {livePhase === 'archived' ? '#stream_offline' : '#stream_online'}
          </span>
        </div>
      </>
    );
  }

  return (
    <>
      <div className={cn(!isPlain && 'font-semibold')}>
        🔴 {isZh ? `${streamer} 开播了！` : `${streamer} is now live!`}
      </div>
      {isCompact ? (
        <div className="text-muted-foreground">{title}</div>
      ) : (
        <>
          <div className={quoteClass}>{title}</div>
          <div className="flex flex-wrap gap-x-3 gap-y-1 text-[11.5px]">
            <span>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '平台' : 'Platform'}
              </span>
              : bilibili
            </span>
            <span>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '分区' : 'Category'}
              </span>
              : {category}
            </span>
          </div>
        </>
      )}
      <div className="pt-0.5 text-[11px] text-muted-foreground">
        <span className={codeClass}>20:00:12</span> ·{' '}
        <span className={cn(!isPlain && 'italic')}>
          {isZh ? '开播' : 'Stream Online'}
        </span>{' '}
        ·{' '}
        <span className={cn(!isPlain && 'text-sky-600 dark:text-sky-400')}>
          #stream_online
        </span>
      </div>
    </>
  );
}

function CompletedScenarioBody({
  isZh,
  isPlain,
  isCompact,
  codeClass,
}: {
  isZh: boolean;
  isPlain: boolean;
  isCompact: boolean;
  codeClass: string;
}) {
  const streamer = isZh ? '星川' : 'Hoshikawa';
  return (
    <>
      <div className={cn(!isPlain && 'font-semibold')}>
        ✅ {isZh ? `完成录制 ${streamer}` : `Finished recording ${streamer}`}
      </div>
      {isCompact ? (
        <div className="text-[11.5px] text-muted-foreground">
          {isZh ? '大小' : 'Size'}: <span className={codeClass}>3.42 GB</span> ·{' '}
          {isZh ? '时长' : 'Duration'}:{' '}
          <span className={codeClass}>2h 14m</span>
        </div>
      ) : (
        <div className="space-y-1 text-[11.5px]">
          <div className="flex flex-wrap gap-x-3 gap-y-1">
            <span>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '大小' : 'Size'}
              </span>
              : <span className={codeClass}>3.42 GB</span>
            </span>
            <span>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '时长' : 'Duration'}
              </span>
              : <span className={codeClass}>2h 14m</span>
            </span>
          </div>
          <div>
            •{' '}
            <span className={cn(!isPlain && 'font-semibold')}>
              {isZh ? '录播' : 'Recording'}
            </span>
            : <span className={codeClass}>sess_9f2a4c</span>
          </div>
        </div>
      )}
      <div className="pt-0.5 text-[11px] text-muted-foreground">
        <span className={codeClass}>22:14:38</span> ·{' '}
        <span className={cn(!isPlain && 'italic')}>
          {isZh ? '录制完成' : 'Recording Completed'}
        </span>{' '}
        ·{' '}
        <span className={cn(!isPlain && 'text-sky-600 dark:text-sky-400')}>
          #download_completed
        </span>
      </div>
    </>
  );
}

function AlertScenarioBody({
  isZh,
  isPlain,
  isCompact,
  detailsOpen,
  onToggleDetails,
  codeClass,
  quoteClass,
}: {
  isZh: boolean;
  isPlain: boolean;
  isCompact: boolean;
  detailsOpen: boolean;
  onToggleDetails: () => void;
  codeClass: string;
  quoteClass: string;
}) {
  return (
    <>
      <div className="flex flex-wrap items-center gap-1.5">
        <span className={cn(!isPlain && 'font-semibold')}>
          💾 {isZh ? '/rec 磁盘空间不足' : 'Low disk space on /rec'}
        </span>
        <span className={codeClass}>{isZh ? '紧急' : 'Critical'}</span>
      </div>
      <div className="space-y-0.5 text-[11.5px]">
        <div className={cn('text-[11px]', !isPlain && 'font-semibold')}>
          {isZh ? '可用空间 / 阈值' : 'Free / threshold'}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span className="tracking-tighter text-rose-500">▰▱▱▱▱▱▱▱▱▱</span>
          <span className={codeClass}>5% · 512 MB / 10 GB</span>
        </div>
      </div>
      {!isCompact && (
        <>
          <div className="space-y-1 text-[11.5px]">
            <div>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '路径' : 'Path'}
              </span>
              {isZh ? '：' : ': '}
              <span className={codeClass}>/rec</span>
            </div>
            <div>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '可用空间' : 'Available'}
              </span>
              {isZh ? '：' : ': '}
              <span className={codeClass}>512 MB</span>
            </div>
            <div>
              •{' '}
              <span className={cn(!isPlain && 'font-semibold')}>
                {isZh ? '阈值' : 'Threshold'}
              </span>
              {isZh ? '：' : ': '}
              <span className={codeClass}>10 GB</span>
            </div>
          </div>
          <div className="space-y-1">
            <div className={cn('text-[11.5px]', !isPlain && 'font-semibold')}>
              📄{' '}
              {isZh ? '排查建议与探测详情' : 'Troubleshooting & probe details'}
            </div>
            <div className={cn(quoteClass, 'space-y-1 text-[11px]')}>
              <button
                type="button"
                onClick={onToggleDetails}
                className="flex w-full items-start justify-between gap-2 text-left text-muted-foreground"
              >
                <span className={cn(!detailsOpen && 'line-clamp-2')}>
                  {isZh
                    ? '输出目录空间已低于临界阈值。请通过 rust-srec 界面清理旧录制或扩容底层卷；空间恢复后系统将在 30 秒内自动恢复录制。'
                    : 'Free space dropped below the critical threshold. Clean up old recordings via the rust-srec UI or expand the volume; recordings resume automatically within 30 seconds.'}
                </span>
                {detailsOpen ? (
                  <ChevronUp className="mt-0.5 h-3.5 w-3.5 shrink-0 opacity-60" />
                ) : (
                  <ChevronDown className="mt-0.5 h-3.5 w-3.5 shrink-0 opacity-60" />
                )}
              </button>
            </div>
          </div>
        </>
      )}
      <div className="pt-0.5 text-[11px] text-muted-foreground">
        <span className={codeClass}>23:08:03</span> ·{' '}
        <span className={cn(!isPlain && 'italic')}>
          {isZh ? '磁盘空间不足' : 'Low Disk Space'}
        </span>{' '}
        ·{' '}
        <span className={cn(!isPlain && 'text-sky-600 dark:text-sky-400')}>
          #out_of_space
        </span>
      </div>
    </>
  );
}
