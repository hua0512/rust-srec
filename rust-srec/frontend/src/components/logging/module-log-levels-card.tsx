import { useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { AnimatePresence, motion } from 'motion/react';
import type { I18n } from '@lingui/core';
import { msg, ph, plural, t } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  Bell,
  Bot,
  Box,
  Check,
  Clapperboard,
  Copy,
  Cpu,
  Database,
  Download,
  Film,
  Globe,
  HardDrive,
  Layers,
  Loader2,
  Lock,
  Network,
  Pencil,
  Plug,
  Plus,
  Radio,
  RotateCcw,
  Save,
  Server,
  SlidersHorizontal,
  Terminal,
  Video,
  Wand2,
  Workflow,
  Wrench,
  X,
  Zap,
  type LucideIcon,
} from 'lucide-react';
import { toast } from 'sonner';

import { queryKeys } from '@/api/query-keys';
import {
  isLogLevel,
  isValidModuleTarget,
  LOG_FILTER_PRESETS,
  LOG_LEVELS,
  matchLogFilterPreset,
  parseLogFilterState,
  serializeLogFilterState,
  validateRawFilterDirective,
  type LogFilterPresetId,
  type LogLevel,
  type ParsedLogFilter,
  type RawDirectiveValidationError,
} from '@/api/schemas/logging';
import { LOG_LEVEL_STYLE } from '@/components/logging/log-level-style';
import { QueryError } from '@/components/shared/query-error';
import { UnsavedChangesGuard } from '@/components/shared/unsaved-changes-guard';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import {
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from '@/components/ui/command';
import { Input } from '@/components/ui/input';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { useCopyToClipboard } from '@/hooks/use-copy-to-clipboard';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { errorMessage } from '@/lib/api-error';
import { cn } from '@/lib/utils';
import { getLoggingConfig, updateLoggingFilter } from '@/server/functions';

type ModuleCategory = 'application' | 'media' | 'infrastructure' | 'other';

const MODULE_CATEGORY_ORDER: readonly ModuleCategory[] = [
  'application',
  'media',
  'infrastructure',
  'other',
];

/** Fallback list when the backend response omits `available_modules`. */
const FALLBACK_MODULES = [
  'rust_srec',
  'srec_recorder',
  'srec_engines',
  'srec_pipeline',
  'srec_processors',
  'srec_api',
  'srec_notify',
  'srec_sqlite',
  'srec_core',
  'mesio_engine',
  'platforms_parser',
  'flv',
  'flv_fix',
  'hls',
  'hls_fix',
  'mp4',
  'pipeline_common',
  'process_utils',
  'sqlx',
  'reqwest',
  'tower_http',
  'axum',
  'rmcp',
  'rustls',
  'hyper_util',
  'h2',
  'tokio_tungstenite',
] as const;

const MODULE_CATEGORIES: Record<string, ModuleCategory> = {
  rust_srec: 'application',
  srec_recorder: 'application',
  srec_engines: 'application',
  srec_pipeline: 'application',
  srec_processors: 'application',
  srec_api: 'application',
  srec_notify: 'application',
  srec_sqlite: 'application',
  srec_core: 'application',
  mesio_engine: 'media',
  platforms_parser: 'media',
  flv: 'media',
  flv_fix: 'media',
  hls: 'media',
  hls_fix: 'media',
  mp4: 'media',
  pipeline_common: 'media',
  process_utils: 'media',
  sqlx: 'infrastructure',
  reqwest: 'infrastructure',
  tower_http: 'infrastructure',
  axum: 'infrastructure',
  rmcp: 'infrastructure',
  rustls: 'infrastructure',
  hyper_util: 'infrastructure',
  h2: 'infrastructure',
  tokio_tungstenite: 'infrastructure',
};

const MODULE_ICONS: Record<string, LucideIcon> = {
  rust_srec: Cpu,
  srec_recorder: Video,
  srec_engines: Zap,
  srec_pipeline: Workflow,
  srec_processors: Wand2,
  srec_api: Server,
  srec_notify: Bell,
  srec_sqlite: HardDrive,
  srec_core: Box,
  mesio_engine: Download,
  platforms_parser: Globe,
  flv: Film,
  flv_fix: Wrench,
  hls: Radio,
  hls_fix: Wrench,
  mp4: Clapperboard,
  pipeline_common: Workflow,
  process_utils: Terminal,
  sqlx: Database,
  reqwest: Network,
  tower_http: Layers,
  axum: Server,
  rmcp: Bot,
  rustls: Lock,
  hyper_util: Network,
  h2: Network,
  tokio_tungstenite: Plug,
};

const LEVEL_LABELS: Record<LogLevel, string> = {
  trace: 'Trace',
  debug: 'Debug',
  info: 'Info',
  warn: 'Warn',
  error: 'Error',
  off: 'Off',
};

const EMPTY_FILTER_STATE: ParsedLogFilter = {
  defaultLevel: null,
  modules: [],
  extraDirectives: [],
};

function getModuleIcon(name: string): LucideIcon {
  return MODULE_ICONS[name] ?? Terminal;
}

function getModuleCategory(name: string): ModuleCategory {
  return MODULE_CATEGORIES[name] ?? 'other';
}

function getModuleCategoryLabel(category: ModuleCategory, i18n: I18n): string {
  switch (category) {
    case 'application':
      return i18n._(
        msg({ context: 'log-module-group', message: 'Application' }),
      );
    case 'media':
      return i18n._(
        msg({ context: 'log-module-group', message: 'Streaming & Media' }),
      );
    case 'infrastructure':
      return i18n._(
        msg({
          context: 'log-module-group',
          message: 'Network & Infrastructure',
        }),
      );
    case 'other':
      return i18n._(
        msg({ context: 'log-module-group', message: 'Other Modules' }),
      );
  }
}

function getLocalizedModuleDescription(
  name: string,
  i18n: I18n,
): string | undefined {
  switch (name) {
    case 'rust_srec':
      return i18n._(msg`Main application (all backend modules)`);
    case 'srec_recorder':
      return i18n._(msg`Streamer monitoring, recording, credentials & danmu`);
    case 'srec_engines':
      return i18n._(msg`Download engines (FFmpeg, Streamlink, Mesio)`);
    case 'srec_pipeline':
      return i18n._(msg`Post-processing job queue & workflows`);
    case 'srec_processors':
      return i18n._(msg`Post-processing actions (remux, transcode, uploads)`);
    case 'srec_api':
      return i18n._(msg`Web API, WebSocket & MCP server`);
    case 'srec_notify':
      return i18n._(msg`Notification channels & alerts`);
    case 'srec_sqlite':
      return i18n._(msg`Database repositories & persistence`);
    case 'srec_core':
      return i18n._(msg`Core domain models & utilities`);
    case 'mesio_engine':
      return i18n._(msg`Download engine (mesio)`);
    case 'platforms_parser':
      return i18n._(msg`Platform URL extractors`);
    case 'flv':
      return i18n._(msg`FLV parser`);
    case 'flv_fix':
      return i18n._(msg`FLV stream fixing pipeline`);
    case 'hls':
      return i18n._(msg`HLS parser`);
    case 'hls_fix':
      return i18n._(msg`HLS stream fixing pipeline`);
    case 'mp4':
      return i18n._(msg`MP4 / fMP4 parser`);
    case 'pipeline_common':
      return i18n._(msg`Shared pipeline utilities`);
    case 'process_utils':
      return i18n._(msg`External process execution`);
    case 'sqlx':
      return i18n._(msg`Database queries`);
    case 'reqwest':
      return i18n._(msg`HTTP requests`);
    case 'tower_http':
      return i18n._(msg`HTTP middleware`);
    case 'axum':
      return i18n._(msg`Web server framework`);
    case 'rmcp':
      return i18n._(msg`MCP protocol server`);
    case 'rustls':
      return i18n._(msg`TLS / SSL connections`);
    case 'hyper_util':
      return i18n._(msg`HTTP connection pool`);
    case 'h2':
      return i18n._(msg`HTTP/2 protocol`);
    case 'tokio_tungstenite':
      return i18n._(msg`WebSocket connections`);
    default:
      return undefined;
  }
}

function formatRawDirectiveError(
  error: RawDirectiveValidationError,
  i18n: I18n,
): string {
  switch (error.kind) {
    case 'empty':
      return i18n._(msg`Filter directive cannot be empty.`);
    case 'unbalanced_brackets':
      return i18n._(msg`Unmatched brackets or braces in filter directive.`);
    case 'invalid_token':
      return i18n._(
        msg`Invalid filter entry “${ph({ token: error.token })}”. Use module=level (for example, rust_srec=debug).`,
      );
  }
}

function getLogLevelHint(level: LogLevel, i18n: I18n): string {
  switch (level) {
    case 'trace':
      return i18n._(
        msg({ context: 'log-level-hint', message: 'Most verbose' }),
      );
    case 'debug':
      return i18n._(
        msg({ context: 'log-level-hint', message: 'Troubleshooting' }),
      );
    case 'info':
      return i18n._(msg({ context: 'log-level-hint', message: 'Normal' }));
    case 'warn':
      return i18n._(msg({ context: 'log-level-hint', message: 'Warnings+' }));
    case 'error':
      return i18n._(msg({ context: 'log-level-hint', message: 'Errors only' }));
    case 'off':
      return i18n._(msg({ context: 'log-level-hint', message: 'Disabled' }));
  }
}

interface LogLevelSelectProps {
  value: LogLevel;
  onChange: (level: LogLevel) => void;
  ariaLabel: string;
  disabled?: boolean;
}

/**
 * Compact level-tinted pill `<Select>` that keeps each module card quiet at
 * rest while listing all six levels with brief hints on demand.
 */
function LogLevelSelect({
  value,
  onChange,
  ariaLabel,
  disabled,
}: LogLevelSelectProps) {
  const { i18n } = useLingui();
  const activeStyle = LOG_LEVEL_STYLE[value];

  return (
    <Select
      value={value}
      disabled={disabled}
      onValueChange={(next) => onChange(next as LogLevel)}
    >
      <SelectTrigger
        size="sm"
        aria-label={ariaLabel}
        className={cn(
          'h-[30px] min-w-[96px] gap-2 rounded-lg px-2.5 text-xs font-semibold shadow-2xs transition-colors',
          activeStyle.selectTriggerClassName,
        )}
      >
        <span className="inline-flex items-center gap-1.5">
          <span
            className={cn(
              'size-1.5 shrink-0 rounded-full',
              activeStyle.dotClassName,
            )}
            aria-hidden="true"
          />
          <span>{LEVEL_LABELS[value]}</span>
        </span>
      </SelectTrigger>
      <SelectContent
        align="end"
        className="min-w-[12.5rem] rounded-xl border-border/60 shadow-xl"
      >
        {LOG_LEVELS.map((level) => {
          const style = LOG_LEVEL_STYLE[level];
          return (
            <SelectItem key={level} value={level} className="rounded-lg py-1.5">
              <div className="flex items-center gap-2">
                <span
                  className={cn(
                    'size-1.5 shrink-0 rounded-full',
                    style.dotClassName,
                  )}
                  aria-hidden="true"
                />
                <span
                  className={cn(
                    'min-w-[2.6rem] text-xs font-semibold',
                    style.textClassName,
                  )}
                >
                  {LEVEL_LABELS[level]}
                </span>
                <span className="text-[11px] text-muted-foreground">
                  {getLogLevelHint(level, i18n)}
                </span>
              </div>
            </SelectItem>
          );
        })}
      </SelectContent>
    </Select>
  );
}

interface AvailableModuleOption {
  name: string;
  description: string;
  category: ModuleCategory;
}

interface AddModulePopoverProps {
  availableModules: AvailableModuleOption[];
  configuredModules: ReadonlySet<string>;
  hasDefaultLevel: boolean;
  onAddModule: (module: string) => void;
  onAddDefaultLevel: (level: LogLevel) => void;
}

function AddModulePopover({
  availableModules,
  configuredModules,
  hasDefaultLevel,
  onAddModule,
  onAddDefaultLevel,
}: AddModulePopoverProps) {
  const { i18n } = useLingui();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');

  const trimmed = search.trim();
  const query = trimmed.toLowerCase();

  const filteredModules = useMemo(() => {
    if (!query) return availableModules;
    return availableModules.filter(
      (mod) =>
        mod.name.toLowerCase().includes(query) ||
        mod.description.toLowerCase().includes(query),
    );
  }, [availableModules, query]);

  const groupedModules = useMemo(() => {
    const groups = new Map<ModuleCategory, AvailableModuleOption[]>();
    for (const mod of filteredModules) {
      const bucket = groups.get(mod.category);
      if (bucket) bucket.push(mod);
      else groups.set(mod.category, [mod]);
    }
    return MODULE_CATEGORY_ORDER.filter((category) => groups.has(category)).map(
      (category) => ({
        category,
        items: groups.get(category) ?? [],
      }),
    );
  }, [filteredModules]);

  const exactMatchInAvailable = availableModules.some(
    (mod) => mod.name === trimmed,
  );
  const alreadyConfigured =
    trimmed.length > 0 && configuredModules.has(trimmed);
  const typedBareLevel =
    trimmed.length > 0 && isLogLevel(trimmed)
      ? (trimmed.toLowerCase() as LogLevel)
      : null;
  const canAddCustomTarget =
    trimmed.length > 0 &&
    !exactMatchInAvailable &&
    !alreadyConfigured &&
    isValidModuleTarget(trimmed);

  const globalFallbackLabel = i18n._(msg`Global default`);
  const showGlobalDefaultOption =
    !hasDefaultLevel &&
    (!query ||
      'default'.includes(query) ||
      'global'.includes(query) ||
      globalFallbackLabel.toLowerCase().includes(query));

  const closeAndReset = () => {
    setOpen(false);
    setSearch('');
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setSearch('');
      }}
    >
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="h-8 gap-1.5 rounded-[9px] border-border/70 bg-card px-3 text-xs shadow-2xs"
        >
          <Plus className="size-3.5" aria-hidden="true" />
          <Trans>Add module</Trans>
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        className="w-84 overflow-hidden rounded-xl border-border/60 p-0 shadow-xl"
      >
        <Command shouldFilter={false}>
          <CommandInput
            value={search}
            onValueChange={setSearch}
            placeholder={i18n._(msg`Search or enter module...`)}
          />
          <CommandList className="max-h-80">
            {groupedModules.map(({ category, items }) => (
              <CommandGroup
                key={category}
                heading={getModuleCategoryLabel(category, i18n)}
              >
                {items.map((mod) => {
                  const Icon = getModuleIcon(mod.name);
                  return (
                    <CommandItem
                      key={mod.name}
                      value={mod.name}
                      onSelect={() => {
                        onAddModule(mod.name);
                        closeAndReset();
                      }}
                      className="flex items-center gap-2.5 py-2"
                    >
                      <span
                        className="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted/80 text-muted-foreground"
                        aria-hidden="true"
                      >
                        <Icon className="size-3.5" />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-mono text-xs font-semibold text-foreground">
                          {mod.name}
                        </div>
                        <div className="truncate text-xs text-muted-foreground">
                          {mod.description}
                        </div>
                      </div>
                    </CommandItem>
                  );
                })}
              </CommandGroup>
            ))}

            {canAddCustomTarget && (
              <CommandGroup heading={i18n._(msg`Custom target`)}>
                <CommandItem
                  value={`custom:${trimmed}`}
                  onSelect={() => {
                    onAddModule(trimmed);
                    closeAndReset();
                  }}
                  className="flex items-center gap-2.5 py-2"
                >
                  <span
                    className="flex size-7 shrink-0 items-center justify-center rounded-md bg-primary/10 text-primary"
                    aria-hidden="true"
                  >
                    <Plus className="size-3.5" />
                  </span>
                  <span className="truncate text-xs">
                    <Trans>
                      Add{' '}
                      <code className="font-mono font-semibold">{trimmed}</code>
                    </Trans>
                  </span>
                </CommandItem>
              </CommandGroup>
            )}

            {typedBareLevel && !hasDefaultLevel && (
              <CommandGroup heading={i18n._(msg`Global fallback`)}>
                <CommandItem
                  value={`default:${typedBareLevel}`}
                  onSelect={() => {
                    onAddDefaultLevel(typedBareLevel);
                    closeAndReset();
                  }}
                  className="flex items-center gap-2.5 py-2"
                >
                  <span
                    className="flex size-7 shrink-0 items-center justify-center rounded-md bg-primary/10 text-primary"
                    aria-hidden="true"
                  >
                    <Globe className="size-3.5" />
                  </span>
                  <span className="text-xs">
                    <Trans>
                      Set global default to{' '}
                      <code className="font-mono font-semibold uppercase">
                        {typedBareLevel}
                      </code>
                    </Trans>
                  </span>
                </CommandItem>
              </CommandGroup>
            )}

            {showGlobalDefaultOption && !typedBareLevel && (
              <CommandGroup heading={i18n._(msg`Global fallback`)}>
                <CommandItem
                  value="__global_default__"
                  onSelect={() => {
                    onAddDefaultLevel('info');
                    closeAndReset();
                  }}
                  className="flex items-center gap-2.5 py-2"
                >
                  <span
                    className="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted/80 text-muted-foreground"
                    aria-hidden="true"
                  >
                    <Globe className="size-3.5" />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="text-xs font-semibold text-foreground">
                      <Trans>Global default</Trans>
                    </div>
                    <div className="truncate text-xs text-muted-foreground">
                      <Trans>Fallback level for unlisted modules</Trans>
                    </div>
                  </div>
                </CommandItem>
              </CommandGroup>
            )}

            {alreadyConfigured && (
              <p
                className={cn(
                  'px-3 text-center text-xs text-muted-foreground',
                  filteredModules.length > 0
                    ? 'border-t border-border/40 py-2'
                    : 'py-4',
                )}
              >
                <Trans>
                  <code className="font-mono">{trimmed}</code> is already in the
                  list.
                </Trans>
              </p>
            )}

            {trimmed.length > 0 &&
              filteredModules.length === 0 &&
              !canAddCustomTarget &&
              !alreadyConfigured &&
              !(typedBareLevel && !hasDefaultLevel) && (
                <p className="px-3 py-4 text-center text-xs text-muted-foreground">
                  <Trans>
                    Enter a crate or module path, such as{' '}
                    <code className="font-mono">srec_recorder::monitor</code>.
                  </Trans>
                </p>
              )}

            {trimmed.length === 0 &&
              filteredModules.length === 0 &&
              !showGlobalDefaultOption && (
                <p className="px-3 py-4 text-center text-xs text-muted-foreground">
                  <Trans>
                    All built-in modules are added. Type a crate or module path
                    to add a custom target.
                  </Trans>
                </p>
              )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

/** Syntax-tinted rendering of the serialized directive that wraps cleanly at commas. */
function FilterDirectiveDisplay({ state }: { state: ParsedLogFilter }) {
  const tokens: Array<{
    key: string;
    target?: string;
    level?: LogLevel;
    raw?: string;
  }> = [];

  if (state.defaultLevel) {
    tokens.push({ key: '__default__', level: state.defaultLevel });
  }
  for (const entry of state.modules) {
    tokens.push({
      key: `mod:${entry.module}`,
      target: entry.module,
      level: entry.level,
    });
  }
  state.extraDirectives.forEach((raw, index) => {
    tokens.push({ key: `extra:${index}:${raw}`, raw });
  });

  if (tokens.length === 0) {
    return (
      <span className="font-mono text-xs text-muted-foreground/70">
        <Trans>(empty)</Trans>
      </span>
    );
  }

  return (
    <code className="block font-mono text-[11.5px] leading-relaxed [overflow-wrap:anywhere] select-text">
      {tokens.map((token, index) => (
        <span key={token.key}>
          {index > 0 && (
            <>
              <span className="text-muted-foreground/45">,</span>
              <wbr />
            </>
          )}
          <span className="whitespace-nowrap">
            {token.raw !== undefined ? (
              <span className="text-foreground/85">{token.raw}</span>
            ) : token.target ? (
              <>
                <span className="text-foreground/85">{token.target}</span>
                <span className="text-muted-foreground/50">=</span>
                <span
                  className={cn(
                    'font-semibold',
                    token.level && LOG_LEVEL_STYLE[token.level].textClassName,
                  )}
                >
                  {token.level}
                </span>
              </>
            ) : (
              <span
                className={cn(
                  'font-semibold',
                  token.level && LOG_LEVEL_STYLE[token.level].textClassName,
                )}
              >
                {token.level}
              </span>
            )}
          </span>
        </span>
      ))}
    </code>
  );
}

function ModuleLogLevelsSkeleton() {
  return (
    <div className={cn(cardSurfaceVariants(), '@container overflow-hidden')}>
      <div className="flex flex-wrap items-center justify-between gap-4 border-b border-border/50 bg-gradient-to-br from-primary/[0.06] via-transparent to-transparent px-5 py-4">
        <div className="flex items-center gap-3">
          <Skeleton className="size-10 rounded-xl" />
          <div className="space-y-1.5">
            <Skeleton className="h-4 w-36" />
            <Skeleton className="h-3 w-56" />
          </div>
        </div>
        <div className="flex items-center gap-2">
          <Skeleton className="h-8 w-36 rounded-lg" />
          <Skeleton className="h-8 w-24 rounded-lg" />
        </div>
      </div>
      <div className="grid grid-cols-1 gap-2.5 p-5 @xl:grid-cols-2 @5xl:grid-cols-3">
        {Array.from({ length: 6 }).map((_, index) => (
          <div
            key={index}
            className="flex items-center justify-between gap-3 rounded-xl border border-border/60 p-3"
          >
            <div className="flex items-center gap-2.5">
              <Skeleton className="size-9 rounded-lg" />
              <div className="space-y-1.5">
                <Skeleton className="h-3.5 w-24" />
                <Skeleton className="h-3 w-16" />
              </div>
            </div>
            <Skeleton className="h-7.5 w-24 rounded-lg" />
          </div>
        ))}
      </div>
      <div className="border-t border-border/50 bg-muted/25 px-5 py-3">
        <Skeleton className="h-4 w-2/3" />
      </div>
    </div>
  );
}

/**
 * Bento-style editor for per-module tracing log levels, integrated presets,
 * custom targets, and raw `EnvFilter` directives.
 */
export function ModuleLogLevelsCard() {
  const queryClient = useQueryClient();
  const { i18n } = useLingui();
  const prefersReducedMotion = usePrefersReducedMotion();
  const { copy, copied } = useCopyToClipboard();

  const [filterState, setFilterState] =
    useState<ParsedLogFilter>(EMPTY_FILTER_STATE);
  const [isEditingRaw, setIsEditingRaw] = useState(false);
  const [rawDraft, setRawDraft] = useState('');
  const [rawError, setRawError] = useState<string | null>(null);
  const rawInputRef = useRef<HTMLInputElement>(null);
  const lastSyncedFilterRef = useRef<string | undefined>(undefined);

  const {
    data: config,
    isLoading,
    error,
    refetch,
  } = useQuery({
    queryKey: queryKeys.logging.config(),
    queryFn: () => getLoggingConfig(),
  });

  // Sync draft state only when the server's filter actually changes, so
  // background refetches with the same directive never wipe in-progress edits.
  useEffect(() => {
    if (
      config?.filter !== undefined &&
      config.filter !== lastSyncedFilterRef.current
    ) {
      lastSyncedFilterRef.current = config.filter;
      setFilterState(parseLogFilterState(config.filter));
      setIsEditingRaw(false);
      setRawError(null);
    }
  }, [config?.filter]);

  const savedState = useMemo(
    () => parseLogFilterState(config?.filter ?? ''),
    [config?.filter],
  );
  const savedDirective = useMemo(
    () => serializeLogFilterState(savedState),
    [savedState],
  );
  const currentDirective = useMemo(
    () => serializeLogFilterState(filterState),
    [filterState],
  );

  const effectiveDirective = isEditingRaw ? rawDraft.trim() : currentDirective;
  const isDirty = useMemo(() => {
    if (config === undefined) return false;
    if (isEditingRaw) {
      const parsedDraft = serializeLogFilterState(
        parseLogFilterState(rawDraft),
      );
      return parsedDraft !== savedDirective;
    }
    return currentDirective !== savedDirective;
  }, [config, isEditingRaw, rawDraft, currentDirective, savedDirective]);

  const savedModuleMap = useMemo(
    () =>
      new Map(savedState.modules.map((entry) => [entry.module, entry.level])),
    [savedState.modules],
  );

  const configuredModules = useMemo(
    () => new Set(filterState.modules.map((entry) => entry.module)),
    [filterState.modules],
  );

  const { knownModuleNames, backendDescriptions, availableModules } =
    useMemo(() => {
      const descMap = new Map<string, string>();
      const orderedNames: string[] = [];
      const seen = new Set<string>();

      for (const item of config?.available_modules ?? []) {
        descMap.set(item.name, item.description);
        if (!seen.has(item.name)) {
          seen.add(item.name);
          orderedNames.push(item.name);
        }
      }
      for (const fallback of FALLBACK_MODULES) {
        if (!seen.has(fallback)) {
          seen.add(fallback);
          orderedNames.push(fallback);
        }
      }

      const available: AvailableModuleOption[] = orderedNames
        .filter((name) => !configuredModules.has(name))
        .map((name) => ({
          name,
          description:
            getLocalizedModuleDescription(name, i18n) ??
            descMap.get(name) ??
            name,
          category: getModuleCategory(name),
        }));

      return {
        knownModuleNames: seen,
        backendDescriptions: descMap,
        availableModules: available,
      };
    }, [config?.available_modules, configuredModules, i18n]);

  const changeCount = useMemo(() => {
    let count = 0;
    if (filterState.defaultLevel !== savedState.defaultLevel) count++;
    for (const entry of filterState.modules) {
      const savedLevel = savedModuleMap.get(entry.module);
      if (savedLevel !== entry.level) count++;
    }
    for (const savedEntry of savedState.modules) {
      if (!configuredModules.has(savedEntry.module)) count++;
    }
    if (
      filterState.extraDirectives.join(',') !==
      savedState.extraDirectives.join(',')
    ) {
      count++;
    }
    return count;
  }, [filterState, savedState, savedModuleMap, configuredModules]);

  const activePreset = useMemo(
    () => matchLogFilterPreset(filterState),
    [filterState],
  );

  const updateMutation = useMutation({
    mutationFn: (filter: string) => updateLoggingFilter({ data: { filter } }),
    onSuccess: (updated) => {
      lastSyncedFilterRef.current = updated.filter;
      setFilterState(parseLogFilterState(updated.filter));
      setIsEditingRaw(false);
      setRawError(null);
      queryClient.setQueryData(queryKeys.logging.config(), updated);
      void queryClient.invalidateQueries({
        queryKey: queryKeys.logging.config(),
      });
      toast.success(i18n._(msg`Logging configuration updated`));
    },
    onError: (err) => {
      toast.error(
        errorMessage(err, i18n._(msg`Failed to update logging configuration`)),
      );
    },
  });

  const updateFilterState = (
    updater: (prev: ParsedLogFilter) => ParsedLogFilter,
  ) => {
    setFilterState(updater);
    if (isEditingRaw) {
      setIsEditingRaw(false);
      setRawError(null);
    }
  };

  const handleModuleLevelChange = (module: string, level: LogLevel) => {
    updateFilterState((prev) => ({
      ...prev,
      modules: prev.modules.map((entry) =>
        entry.module === module ? { ...entry, level } : entry,
      ),
    }));
  };

  const handleAddModule = (module: string) => {
    const trimmed = module.trim();
    if (!trimmed) return;
    updateFilterState((prev) => {
      if (prev.modules.some((entry) => entry.module === trimmed)) return prev;
      return {
        ...prev,
        modules: [...prev.modules, { module: trimmed, level: 'info' }],
      };
    });
  };

  const handleRemoveModule = (module: string) => {
    updateFilterState((prev) => ({
      ...prev,
      modules: prev.modules.filter((entry) => entry.module !== module),
    }));
  };

  const handleDefaultLevelChange = (level: LogLevel | null) => {
    updateFilterState((prev) => ({ ...prev, defaultLevel: level }));
  };

  const handleRemoveExtraDirective = (index: number) => {
    updateFilterState((prev) => ({
      ...prev,
      extraDirectives: prev.extraDirectives.filter((_, i) => i !== index),
    }));
  };

  const handleApplyPreset = (presetId: LogFilterPresetId) => {
    setFilterState(parseLogFilterState(LOG_FILTER_PRESETS[presetId]));
    setIsEditingRaw(false);
    setRawError(null);
  };

  const handleDiscard = () => {
    setFilterState(savedState);
    setIsEditingRaw(false);
    setRawError(null);
  };

  const handleStartRawEdit = () => {
    setRawDraft(currentDirective);
    setRawError(null);
    setIsEditingRaw(true);
  };

  const handleCancelRawEdit = () => {
    setIsEditingRaw(false);
    setRawError(null);
  };

  const commitRawDraft = (): string | null => {
    const validationError = validateRawFilterDirective(rawDraft);
    if (validationError) {
      setRawError(formatRawDirectiveError(validationError, i18n));
      rawInputRef.current?.focus();
      return null;
    }
    const parsed = parseLogFilterState(rawDraft);
    setFilterState(parsed);
    setIsEditingRaw(false);
    setRawError(null);
    return serializeLogFilterState(parsed);
  };

  const handleSave = () => {
    if (isEditingRaw) {
      const committed = commitRawDraft();
      if (!committed) return;
      updateMutation.mutate(committed);
      return;
    }
    if (!currentDirective) return;
    updateMutation.mutate(currentDirective);
  };

  const handleCopyDirective = () => {
    if (!currentDirective) return;
    void copy(currentDirective, i18n._(msg`Filter directive copied`));
  };

  if (isLoading) {
    return <ModuleLogLevelsSkeleton />;
  }

  if (error && !config) {
    return (
      <div className={cn(cardSurfaceVariants(), 'overflow-hidden p-5')}>
        <QueryError
          title={<Trans>Failed to load logging configuration</Trans>}
          error={error}
          onRetry={() => void refetch()}
        />
      </div>
    );
  }

  const totalCount =
    filterState.modules.length + (filterState.defaultLevel !== null ? 1 : 0);

  const presets: Array<{
    id: LogFilterPresetId;
    label: string;
    tooltip: string;
  }> = [
    {
      id: 'default',
      label: i18n._(msg({ context: 'log-preset', message: 'Default' })),
      tooltip: i18n._(msg`Standard operational logs (info, sqlx=warn)`),
    },
    {
      id: 'debug',
      label: i18n._(msg({ context: 'log-preset', message: 'Debug' })),
      tooltip: i18n._(
        msg`Detailed troubleshooting logs while keeping database queries quiet`,
      ),
    },
    {
      id: 'quiet',
      label: i18n._(msg({ context: 'log-preset', message: 'Quiet' })),
      tooltip: i18n._(msg`Warnings and errors only`),
    },
  ];

  const canSave = effectiveDirective.length > 0 && !updateMutation.isPending;

  return (
    <>
      <UnsavedChangesGuard when={isDirty && !updateMutation.isPending} />

      <section
        className={cn(cardSurfaceVariants(), '@container overflow-hidden')}
      >
        {/* Soft-gradient Hero Header with integrated presets & Add module */}
        <div className="flex flex-wrap items-center justify-between gap-4 border-b border-border/50 bg-gradient-to-br from-primary/[0.06] via-transparent to-transparent px-5 py-4">
          <div className="flex min-w-0 items-center gap-3">
            <div
              className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-primary/20 bg-primary/10 text-primary shadow-2xs"
              aria-hidden="true"
            >
              <SlidersHorizontal className="size-4.5" />
            </div>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base font-semibold tracking-tight text-foreground">
                  <Trans>Module Log Levels</Trans>
                </h2>
                <span className="rounded-full bg-muted/80 px-2 py-0.5 font-mono text-[11px] font-medium text-muted-foreground tabular-nums">
                  {totalCount}
                </span>
                {isDirty && (
                  <span className="inline-flex items-center gap-1.5 rounded-full bg-primary/10 px-2 py-0.5 text-[11px] font-medium text-primary">
                    <span
                      className="size-1.5 rounded-full bg-primary"
                      aria-hidden="true"
                    />
                    {changeCount > 0 ? (
                      t(i18n)`${plural(changeCount, {
                        one: '# unsaved change',
                        other: '# unsaved changes',
                      })}`
                    ) : (
                      <Trans>Unsaved changes</Trans>
                    )}
                  </span>
                )}
              </div>
              <p className="mt-0.5 text-xs text-muted-foreground">
                <Trans>
                  Control verbosity for each module. Lower levels include higher
                  ones.
                </Trans>
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div
              role="group"
              aria-label={i18n._(msg`Presets`)}
              className="inline-flex items-center gap-0.5 rounded-[10px] bg-muted/70 p-[3px] dark:bg-muted/50"
            >
              {presets.map((preset) => {
                const isActive = activePreset === preset.id;
                return (
                  <Tooltip key={preset.id}>
                    <TooltipTrigger asChild>
                      <button
                        type="button"
                        aria-pressed={isActive}
                        onClick={() => handleApplyPreset(preset.id)}
                        className={cn(
                          'h-[26px] rounded-[7px] px-2.5 text-xs font-medium transition-all cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/60',
                          isActive
                            ? 'bg-background text-foreground shadow-xs ring-1 ring-inset ring-border/60 dark:bg-card'
                            : 'text-muted-foreground hover:text-foreground',
                        )}
                      >
                        {preset.label}
                      </button>
                    </TooltipTrigger>
                    <TooltipContent side="bottom">
                      {preset.tooltip}
                    </TooltipContent>
                  </Tooltip>
                );
              })}
            </div>

            <AddModulePopover
              availableModules={availableModules}
              configuredModules={configuredModules}
              hasDefaultLevel={filterState.defaultLevel !== null}
              onAddModule={handleAddModule}
              onAddDefaultLevel={handleDefaultLevelChange}
            />
          </div>
        </div>

        {/* Responsive Bento Module Grid */}
        <div className="space-y-3 p-5">
          {totalCount > 0 ? (
            <div className="grid grid-cols-1 gap-2.5 @xl:grid-cols-2 @5xl:grid-cols-3">
              {/* Optional Global Default Card */}
              {filterState.defaultLevel !== null && (
                <div
                  className={cn(
                    'group/card col-span-full flex items-center justify-between gap-2.5 rounded-xl border px-3 py-2.5 transition-all hover:shadow-xs',
                    LOG_LEVEL_STYLE[filterState.defaultLevel].cardClassName,
                    filterState.defaultLevel !== savedState.defaultLevel
                      ? 'border-primary/40 ring-1 ring-primary/10'
                      : 'border-border/65',
                  )}
                >
                  <div className="flex min-w-0 flex-1 items-center gap-2.5">
                    <span
                      className={cn(
                        'flex size-9 shrink-0 items-center justify-center rounded-[10px] transition-colors',
                        LOG_LEVEL_STYLE[filterState.defaultLevel]
                          .iconTileClassName,
                      )}
                      aria-hidden="true"
                    >
                      <Globe className="size-4" />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <span className="truncate text-[13px] font-semibold text-foreground">
                          <Trans>Global default</Trans>
                        </span>
                        <span className="shrink-0 rounded bg-muted px-1.5 py-0.25 text-[10px] font-medium text-muted-foreground">
                          <Trans context="log fallback">Fallback</Trans>
                        </span>
                        {filterState.defaultLevel !==
                          savedState.defaultLevel && (
                          <span className="shrink-0 rounded-full bg-primary/12 px-1.5 py-0.25 text-[10px] font-medium text-primary">
                            {savedState.defaultLevel === null ? (
                              <Trans context="change status">Added</Trans>
                            ) : (
                              <Trans context="change status">Modified</Trans>
                            )}
                          </span>
                        )}
                      </div>
                      <p className="mt-0.5 truncate text-[11.5px] text-muted-foreground">
                        <Trans>Fallback level for unlisted modules</Trans>
                      </p>
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-1">
                    <LogLevelSelect
                      value={filterState.defaultLevel}
                      onChange={handleDefaultLevelChange}
                      ariaLabel={i18n._(msg`Global default log level`)}
                      disabled={updateMutation.isPending}
                    />
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="-mr-1 size-7 shrink-0 rounded-lg text-muted-foreground/40 transition-all hover:bg-destructive/10 hover:text-destructive focus-visible:text-destructive group-hover/card:text-muted-foreground/80"
                      aria-label={i18n._(msg`Remove global default`)}
                      onClick={() => handleDefaultLevelChange(null)}
                    >
                      <X className="size-3.5" aria-hidden="true" />
                    </Button>
                  </div>
                </div>
              )}

              {/* Per-Module Bento Cards */}
              <AnimatePresence initial={false} mode="popLayout">
                {filterState.modules.map((filter) => {
                  const Icon = getModuleIcon(filter.module);
                  const style = LOG_LEVEL_STYLE[filter.level];
                  const isKnown = knownModuleNames.has(filter.module);
                  const description =
                    getLocalizedModuleDescription(filter.module, i18n) ??
                    backendDescriptions.get(filter.module);
                  const savedLevel = savedModuleMap.get(filter.module);
                  const changeStatus =
                    savedLevel === undefined
                      ? 'added'
                      : savedLevel !== filter.level
                        ? 'modified'
                        : 'unchanged';

                  return (
                    <motion.div
                      key={filter.module}
                      layout={!prefersReducedMotion}
                      initial={
                        prefersReducedMotion
                          ? { opacity: 0 }
                          : { opacity: 0, scale: 0.97 }
                      }
                      animate={{ opacity: 1, scale: 1 }}
                      exit={
                        prefersReducedMotion
                          ? { opacity: 0 }
                          : { opacity: 0, scale: 0.97 }
                      }
                      transition={{ duration: 0.16 }}
                      className={cn(
                        'group/card flex items-center justify-between gap-2.5 rounded-xl border px-3 py-2.5 transition-all hover:shadow-xs',
                        style.cardClassName,
                        changeStatus !== 'unchanged'
                          ? 'border-primary/40 ring-1 ring-primary/10'
                          : 'border-border/65',
                      )}
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-2.5">
                        <span
                          className={cn(
                            'flex size-9 shrink-0 items-center justify-center rounded-[10px] transition-colors',
                            style.iconTileClassName,
                          )}
                          aria-hidden="true"
                        >
                          <Icon className="size-4" />
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <code className="truncate text-[13px] font-semibold tracking-tight text-foreground">
                              {filter.module}
                            </code>
                            {!isKnown && (
                              <span className="shrink-0 rounded bg-muted px-1.5 py-0.25 text-[10px] font-medium text-muted-foreground">
                                <Trans>Custom</Trans>
                              </span>
                            )}
                            {changeStatus === 'added' && (
                              <span className="shrink-0 rounded-full bg-primary/12 px-1.5 py-0.25 text-[10px] font-medium text-primary">
                                <Trans context="change status">Added</Trans>
                              </span>
                            )}
                            {changeStatus === 'modified' && (
                              <span className="shrink-0 rounded-full bg-primary/12 px-1.5 py-0.25 text-[10px] font-medium text-primary">
                                <Trans context="change status">Modified</Trans>
                              </span>
                            )}
                          </div>
                          <p className="mt-0.5 truncate text-[11.5px] text-muted-foreground">
                            {description ?? <Trans>Custom target</Trans>}
                          </p>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-1">
                        <LogLevelSelect
                          value={filter.level}
                          onChange={(level) =>
                            handleModuleLevelChange(filter.module, level)
                          }
                          ariaLabel={i18n._(
                            msg`Log level for ${ph({ module: filter.module })}`,
                          )}
                          disabled={updateMutation.isPending}
                        />
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="-mr-1 size-7 shrink-0 rounded-lg text-muted-foreground/40 transition-all hover:bg-destructive/10 hover:text-destructive focus-visible:text-destructive group-hover/card:text-muted-foreground/80"
                          aria-label={i18n._(
                            msg`Remove ${ph({ module: filter.module })}`,
                          )}
                          onClick={() => handleRemoveModule(filter.module)}
                        >
                          <X className="size-3.5" aria-hidden="true" />
                        </Button>
                      </div>
                    </motion.div>
                  );
                })}
              </AnimatePresence>
            </div>
          ) : (
            <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-border/60 bg-muted/15 px-4 py-9 text-center">
              <Terminal
                className="mb-2.5 size-8 text-muted-foreground/35"
                aria-hidden="true"
              />
              <p className="text-sm font-medium text-foreground">
                <Trans>No modules configured</Trans>
              </p>
              <p className="mt-1 text-xs text-muted-foreground">
                <Trans>
                  Add a module above or apply a preset to configure log levels.
                </Trans>
              </p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="mt-3.5 h-8 gap-1.5 text-xs"
                onClick={() => handleApplyPreset('default')}
              >
                <RotateCcw className="size-3.5" aria-hidden="true" />
                <Trans>Apply default preset</Trans>
              </Button>
            </div>
          )}

          {/* Preserved Advanced Directives (e.g. span filters) */}
          {filterState.extraDirectives.length > 0 && (
            <div className="flex flex-wrap items-center gap-2 rounded-xl border border-border/50 bg-muted/20 px-3.5 py-2 text-xs">
              <span className="font-medium text-muted-foreground">
                <Trans>Advanced rules:</Trans>
              </span>
              {filterState.extraDirectives.map((rule, index) => (
                <span
                  key={`${rule}-${index}`}
                  className="inline-flex items-center gap-1 rounded-md border border-border/60 bg-background/80 px-2 py-0.5 font-mono text-[11px] text-foreground"
                >
                  <span>{rule}</span>
                  <button
                    type="button"
                    aria-label={i18n._(msg`Remove ${ph({ module: rule })}`)}
                    onClick={() => handleRemoveExtraDirective(index)}
                    className="rounded p-0.5 text-muted-foreground/70 transition-colors hover:text-destructive"
                  >
                    <X className="size-3" aria-hidden="true" />
                  </button>
                </span>
              ))}
            </div>
          )}
        </div>

        {/* Docked Current Filter Directive Footer */}
        <div className="border-t border-border/50 bg-muted/25 px-5 py-3">
          {isEditingRaw ? (
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  ref={rawInputRef}
                  autoFocus
                  value={rawDraft}
                  spellCheck={false}
                  autoCapitalize="off"
                  autoCorrect="off"
                  aria-label={i18n._(msg`Filter directive`)}
                  aria-invalid={rawError !== null}
                  placeholder="rust_srec=info,sqlx=warn"
                  className="h-8 flex-1 bg-background/90 font-mono text-xs"
                  onChange={(event) => {
                    setRawDraft(event.target.value);
                    if (rawError) setRawError(null);
                  }}
                  onKeyDown={(event) => {
                    if (
                      event.key === 'Enter' &&
                      !event.nativeEvent.isComposing
                    ) {
                      event.preventDefault();
                      commitRawDraft();
                    } else if (event.key === 'Escape') {
                      event.preventDefault();
                      handleCancelRawEdit();
                    }
                  }}
                />
                <div className="flex items-center gap-1">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="h-8 px-2.5 text-xs text-muted-foreground"
                    onClick={handleCancelRawEdit}
                  >
                    <Trans>Cancel</Trans>
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    className="h-8 px-3 text-xs"
                    onClick={() => {
                      commitRawDraft();
                    }}
                  >
                    <Trans context="filter directive">Apply</Trans>
                  </Button>
                </div>
              </div>
              {rawError ? (
                <p role="alert" className="text-xs text-destructive">
                  {rawError}
                </p>
              ) : (
                <p className="text-[11px] text-muted-foreground">
                  <Trans>
                    Comma-separated rules (for example,{' '}
                    <code className="font-mono">rust_srec=debug,sqlx=warn</code>
                    ). Press Enter to apply.
                  </Trans>
                </p>
              )}
            </div>
          ) : (
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex min-w-0 flex-1 items-baseline gap-2">
                <span className="inline-flex shrink-0 items-center gap-1.5 text-[11.5px] font-medium text-muted-foreground">
                  <Terminal className="size-3.5 shrink-0" aria-hidden="true" />
                  <Trans>Current Filter Directive</Trans>
                </span>
                <div className="min-w-0 flex-1">
                  <FilterDirectiveDisplay state={filterState} />
                </div>
              </div>

              <div className="flex shrink-0 items-center gap-0.5">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={!currentDirective}
                  className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground"
                  onClick={handleCopyDirective}
                >
                  {copied ? (
                    <Check
                      className="size-3.5 text-emerald-600 dark:text-emerald-400"
                      aria-hidden="true"
                    />
                  ) : (
                    <Copy className="size-3.5" aria-hidden="true" />
                  )}
                  <span>
                    {copied ? <Trans>Copied</Trans> : <Trans>Copy</Trans>}
                  </span>
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground"
                  onClick={handleStartRawEdit}
                >
                  <Pencil className="size-3.5" aria-hidden="true" />
                  <span>
                    <Trans>Edit</Trans>
                  </span>
                </Button>
              </div>
            </div>
          )}
        </div>

        {/* Docked Unsaved Changes Bar */}
        <AnimatePresence initial={false}>
          {isDirty && (
            <motion.div
              initial={
                prefersReducedMotion
                  ? { opacity: 0 }
                  : { opacity: 0, height: 0 }
              }
              animate={{ opacity: 1, height: 'auto' }}
              exit={
                prefersReducedMotion
                  ? { opacity: 0 }
                  : { opacity: 0, height: 0 }
              }
              transition={{ duration: 0.16 }}
              className="overflow-hidden"
            >
              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-primary/25 bg-primary/[0.06] px-5 py-2.5">
                <div className="flex items-center gap-2 text-xs font-medium text-foreground">
                  <span
                    className={cn(
                      'size-2 shrink-0 rounded-full',
                      effectiveDirective ? 'bg-primary' : 'bg-amber-500',
                    )}
                    aria-hidden="true"
                  />
                  {effectiveDirective ? (
                    <Trans>You have unsaved changes.</Trans>
                  ) : (
                    <Trans>
                      Add at least one module or discard changes before saving.
                    </Trans>
                  )}
                </div>

                <div className="ml-auto flex items-center gap-2">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-8 gap-1.5 bg-card text-xs"
                    disabled={updateMutation.isPending}
                    onClick={handleDiscard}
                  >
                    <RotateCcw className="size-3.5" aria-hidden="true" />
                    <Trans context="form action">Discard</Trans>
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    className="h-8 gap-1.5 px-3.5 text-xs font-semibold"
                    disabled={!canSave}
                    onClick={handleSave}
                  >
                    {updateMutation.isPending ? (
                      <Loader2
                        className="size-3.5 animate-spin"
                        aria-hidden="true"
                      />
                    ) : (
                      <Save className="size-3.5" aria-hidden="true" />
                    )}
                    {updateMutation.isPending ? (
                      <Trans>Saving...</Trans>
                    ) : (
                      <Trans>Save Changes</Trans>
                    )}
                  </Button>
                </div>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </section>
    </>
  );
}
