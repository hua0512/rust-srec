import {
  AlertTriangle,
  Bug,
  EyeOff,
  Info,
  Terminal,
  XCircle,
  type LucideIcon,
} from 'lucide-react';
import { LogLevel as ProtoLogLevel } from '@/api/proto/gen/log_event_pb.js';
import type { LogLevel } from '@/api/schemas/logging';
import { cn } from '@/lib/utils';

interface LogLevelStyle {
  icon: LucideIcon;
  iconClassName: string;
  /** Accessible foreground colour for level labels and directive tokens. */
  textClassName: string;
  /** Status dot accent inside level selects and options. */
  dotClassName: string;
  /** A level badge's colours. */
  badgeClassName: string;
  /** Tinted domain icon chip inside a module card. */
  iconTileClassName: string;
  /** Subtle ambient wash and hover border accent for a module card. */
  cardClassName: string;
  /** Level-tinted pill styling for the inline level select trigger. */
  selectTriggerClassName: string;
  /** A streamed log row's tint. */
  rowClassName: string;
}

const UNKNOWN_LEVEL_STYLE: LogLevelStyle = {
  icon: Terminal,
  iconClassName: 'text-muted-foreground',
  textClassName: 'text-muted-foreground',
  dotClassName: 'bg-muted-foreground/50',
  badgeClassName: 'bg-muted/60 text-muted-foreground border-border/60',
  iconTileClassName:
    'bg-muted/70 text-muted-foreground ring-1 ring-inset ring-border/60',
  cardClassName: 'bg-card hover:border-border',
  selectTriggerClassName:
    'border-border/70 bg-muted/60 text-muted-foreground hover:bg-muted/80 [&_svg]:text-muted-foreground',
  rowClassName: 'hover:bg-muted/50',
};

/** How each log level looks wherever it is shown. */
export const LOG_LEVEL_STYLE: Record<LogLevel, LogLevelStyle> = {
  trace: {
    icon: Terminal,
    iconClassName: 'text-slate-600 dark:text-slate-400',
    textClassName: 'text-slate-600 dark:text-slate-300',
    dotClassName: 'bg-slate-500 dark:bg-slate-400',
    badgeClassName:
      'bg-slate-500/10 text-slate-700 dark:text-slate-300 border-slate-500/25',
    iconTileClassName:
      'bg-slate-500/10 text-slate-600 dark:text-slate-300 ring-1 ring-inset ring-slate-500/20',
    cardClassName:
      'bg-gradient-to-br from-slate-500/[0.045] via-card to-card hover:border-slate-500/35',
    selectTriggerClassName:
      'border-slate-500/25 bg-slate-500/10 text-slate-700 dark:text-slate-200 hover:bg-slate-500/15 hover:border-slate-500/40 [&_svg]:text-slate-600/70 dark:[&_svg]:text-slate-300/70',
    rowClassName: 'bg-slate-500/5 hover:bg-slate-500/10',
  },
  debug: {
    icon: Bug,
    iconClassName: 'text-blue-600 dark:text-blue-400',
    textClassName: 'text-blue-600 dark:text-blue-400',
    dotClassName: 'bg-blue-500 dark:bg-blue-400',
    badgeClassName:
      'bg-blue-500/10 text-blue-700 dark:text-blue-300 border-blue-500/25',
    iconTileClassName:
      'bg-blue-500/10 text-blue-600 dark:text-blue-400 ring-1 ring-inset ring-blue-500/20',
    cardClassName:
      'bg-gradient-to-br from-blue-500/[0.045] via-card to-card hover:border-blue-500/35',
    selectTriggerClassName:
      'border-blue-500/25 bg-blue-500/10 text-blue-700 dark:text-blue-300 hover:bg-blue-500/15 hover:border-blue-500/40 [&_svg]:text-blue-600/70 dark:[&_svg]:text-blue-300/70',
    rowClassName: 'bg-blue-500/5 hover:bg-blue-500/10',
  },
  info: {
    icon: Info,
    iconClassName: 'text-emerald-600 dark:text-emerald-400',
    textClassName: 'text-emerald-600 dark:text-emerald-400',
    dotClassName: 'bg-emerald-500 dark:bg-emerald-400',
    badgeClassName:
      'bg-emerald-500/10 text-emerald-700 dark:text-emerald-300 border-emerald-500/25',
    iconTileClassName:
      'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400 ring-1 ring-inset ring-emerald-500/20',
    cardClassName:
      'bg-gradient-to-br from-emerald-500/[0.045] via-card to-card hover:border-emerald-500/35',
    selectTriggerClassName:
      'border-emerald-500/25 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300 hover:bg-emerald-500/15 hover:border-emerald-500/40 [&_svg]:text-emerald-600/70 dark:[&_svg]:text-emerald-300/70',
    rowClassName: 'bg-emerald-500/5 hover:bg-emerald-500/10',
  },
  warn: {
    icon: AlertTriangle,
    iconClassName: 'text-amber-600 dark:text-amber-400',
    textClassName: 'text-amber-700 dark:text-amber-400',
    dotClassName: 'bg-amber-500 dark:bg-amber-400',
    badgeClassName:
      'bg-amber-500/10 text-amber-800 dark:text-amber-300 border-amber-500/30',
    iconTileClassName:
      'bg-amber-500/12 text-amber-700 dark:text-amber-400 ring-1 ring-inset ring-amber-500/25',
    cardClassName:
      'bg-gradient-to-br from-amber-500/[0.05] via-card to-card hover:border-amber-500/40',
    selectTriggerClassName:
      'border-amber-500/30 bg-amber-500/12 text-amber-800 dark:text-amber-300 hover:bg-amber-500/18 hover:border-amber-500/45 [&_svg]:text-amber-700/70 dark:[&_svg]:text-amber-300/70',
    rowClassName: 'bg-amber-500/5 hover:bg-amber-500/10',
  },
  error: {
    icon: XCircle,
    iconClassName: 'text-rose-600 dark:text-rose-400',
    textClassName: 'text-rose-600 dark:text-rose-400',
    dotClassName: 'bg-rose-500 dark:bg-rose-400',
    badgeClassName:
      'bg-rose-500/10 text-rose-700 dark:text-rose-300 border-rose-500/25',
    iconTileClassName:
      'bg-rose-500/10 text-rose-600 dark:text-rose-400 ring-1 ring-inset ring-rose-500/20',
    cardClassName:
      'bg-gradient-to-br from-rose-500/[0.045] via-card to-card hover:border-rose-500/35',
    selectTriggerClassName:
      'border-rose-500/25 bg-rose-500/10 text-rose-700 dark:text-rose-300 hover:bg-rose-500/15 hover:border-rose-500/40 [&_svg]:text-rose-600/70 dark:[&_svg]:text-rose-300/70',
    rowClassName: 'bg-rose-500/5 hover:bg-rose-500/10',
  },
  off: {
    ...UNKNOWN_LEVEL_STYLE,
    icon: EyeOff,
    iconClassName: 'text-muted-foreground',
    dotClassName: 'bg-muted-foreground/45',
  },
};

const PROTO_LEVELS: Partial<Record<ProtoLogLevel, LogLevel>> = {
  [ProtoLogLevel.TRACE]: 'trace',
  [ProtoLogLevel.DEBUG]: 'debug',
  [ProtoLogLevel.INFO]: 'info',
  [ProtoLogLevel.WARN]: 'warn',
  [ProtoLogLevel.ERROR]: 'error',
};

/** The level of a streamed log event, or `undefined` for one it does not name. */
export function fromProtoLogLevel(level: ProtoLogLevel): LogLevel | undefined {
  return PROTO_LEVELS[level];
}

/** The style of `level`, or a neutral one for an unnamed level. */
export function logLevelStyle(level: LogLevel | undefined): LogLevelStyle {
  return level ? LOG_LEVEL_STYLE[level] : UNKNOWN_LEVEL_STYLE;
}

export function LogLevelIcon({ level }: { level: LogLevel | undefined }) {
  const { icon: Icon, iconClassName } = logLevelStyle(level);
  return <Icon className={cn('size-3.5 shrink-0', iconClassName)} />;
}
