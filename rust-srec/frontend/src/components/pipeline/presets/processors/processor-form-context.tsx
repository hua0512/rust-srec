import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import {
  get,
  useFormContext,
  useFormState,
  useWatch,
  type Control,
  type FieldPath,
  type FieldValues,
} from 'react-hook-form';
import { z } from 'zod';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { ChevronsDownUp, ChevronsUpDown, Search, X } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { cardSurfaceVariants } from '@/components/ui/card';
import { cn } from '@/lib/utils';

/**
 * Extracts schema defaults for every key of a processor config object, with
 * keys that have no default seeded as `undefined`.
 */
export function getSchemaDefaultValues(
  schema: z.ZodType | null | undefined,
): Record<string, unknown> {
  const inner = schema instanceof z.ZodPipe ? schema.in : schema;
  const seeded: Record<string, unknown> = {};
  if (inner instanceof z.ZodObject) {
    for (const [key, field] of Object.entries(inner.shape)) {
      const result = field.safeParse(undefined);
      seeded[key] = result.success ? result.data : undefined;
    }
  }
  return seeded;
}

function isInheritProxyRoute(value: unknown): boolean {
  return (
    typeof value === 'object' &&
    value !== null &&
    !Array.isArray(value) &&
    'kind' in value &&
    (value as { kind?: unknown }).kind === 'inherit'
  );
}

/**
 * True when a field's current form value differs from its schema default.
 * Treats null/empty-string/inherit-proxy overrides as equivalent to `undefined`
 * when the default itself is unset.
 */
function isConfigValueModified(
  current: unknown,
  defaultValue: unknown,
): boolean {
  if (defaultValue === undefined) {
    if (current === undefined || current === null || current === '') {
      return false;
    }
    if (isInheritProxyRoute(current)) {
      return false;
    }
    if (Array.isArray(current)) {
      return current.length > 0;
    }
    if (typeof current === 'object') {
      return Object.keys(current as Record<string, unknown>).length > 0;
    }
    return true;
  }

  if (Array.isArray(defaultValue)) {
    const arr = Array.isArray(current) ? current : [];
    return JSON.stringify(arr) !== JSON.stringify(defaultValue);
  }

  if (typeof defaultValue === 'object' && defaultValue !== null) {
    const obj = typeof current === 'object' && current !== null ? current : {};
    return JSON.stringify(obj) !== JSON.stringify(defaultValue);
  }

  if (typeof defaultValue === 'boolean') {
    return Boolean(current ?? defaultValue) !== defaultValue;
  }

  if (typeof defaultValue === 'string') {
    return (current ?? '') !== defaultValue;
  }

  return current !== defaultValue;
}

/**
 * Extracts localized searchable text from labels, descriptions and headings
 * inside an element, skipping interactive control values and reset buttons.
 */
function extractFilterText(element: HTMLElement | null): string {
  if (!element) return '';
  const nodes = element.querySelectorAll(
    '[data-slot="form-label"], [data-slot="form-description"], [data-filter-text], h3, h4',
  );
  if (nodes.length === 0) {
    return (element.textContent ?? '').trim().toLowerCase();
  }
  const chunks: string[] = [];
  for (const node of nodes) {
    const text = node.textContent?.trim();
    if (text) chunks.push(text);
  }
  return chunks.join(' ').toLowerCase();
}

interface ProcessorFormContextValue {
  pathPrefix?: string;
  defaults: Record<string, unknown>;
  values: Record<string, unknown>;
  isReadOnly: boolean;
  searchQuery: string;
  setSearchQuery: (query: string) => void;
  onlyModified: boolean;
  setOnlyModified: (value: boolean) => void;
  isFiltering: boolean;
  modifiedCount: number;
  isFieldModified: (key: string) => boolean;
  hasAnyModified: (keys: readonly string[]) => boolean;
  resetField: (key: string) => void;
  openDisclosures: ReadonlySet<string>;
  disclosureCount: number;
  registerDisclosure: (id: string, defaultOpen: boolean) => () => void;
  setDisclosureOpen: (id: string, open: boolean) => void;
  expandAllDisclosures: () => void;
  collapseAllDisclosures: () => void;
  reportSectionVisibility: (id: string, visible: boolean | null) => void;
  clearFilters: () => void;
}

const ProcessorFormContext = createContext<ProcessorFormContextValue | null>(
  null,
);

export function useProcessorFormContext(): ProcessorFormContextValue | null {
  return useContext(ProcessorFormContext);
}

/**
 * Section-scoped context letting child fields know when their enclosing
 * section title already matched the active search query.
 */
const SectionTitleMatchContext = createContext<boolean>(false);

export function SectionTitleMatchProvider({
  matched,
  children,
}: {
  matched: boolean;
  children: ReactNode;
}) {
  return (
    <SectionTitleMatchContext.Provider value={matched}>
      {children}
    </SectionTitleMatchContext.Provider>
  );
}

export function useSectionTitleMatched(): boolean {
  return useContext(SectionTitleMatchContext);
}

/** Extracts the schema key from a full `FieldPath`, stripping `pathPrefix`. */
export function stripPathPrefix(fullPath: string, pathPrefix?: string): string {
  if (!pathPrefix) return fullPath;
  const prefixWithDot = `${pathPrefix}.`;
  return fullPath.startsWith(prefixWithDot)
    ? fullPath.slice(prefixWithDot.length)
    : fullPath;
}

/**
 * Shared state provider for a processor configuration form.
 *
 * Tracks non-default field overrides, single-field resets, localized search,
 * "modified only" filtering, and disclosure expand/collapse coordination across
 * both `PresetEditor` and `StepConfigDialog`.
 */
export function ProcessorFormRoot({
  schema,
  control,
  pathPrefix,
  className,
  children,
}: {
  schema?: z.ZodType;
  control: Control<FieldValues>;
  pathPrefix?: string;
  className?: string;
  children: ReactNode;
}) {
  const { setValue } = useFormContext();
  const { disabled } = useFormState({ control });
  const defaults = useMemo(() => getSchemaDefaultValues(schema), [schema]);

  const watchedRoot = useWatch({ control });
  const values = useMemo<Record<string, unknown>>(() => {
    const raw = pathPrefix ? get(watchedRoot, pathPrefix) : watchedRoot;
    if (raw && typeof raw === 'object' && !Array.isArray(raw)) {
      return raw as Record<string, unknown>;
    }
    return {};
  }, [watchedRoot, pathPrefix]);

  const [searchQuery, setSearchQuery] = useState('');
  const [onlyModified, setOnlyModified] = useState(false);
  const [registeredDisclosures, setRegisteredDisclosures] = useState<string[]>(
    [],
  );
  const [openDisclosures, setOpenDisclosures] = useState<Set<string>>(
    () => new Set(),
  );
  const [sectionVisibility, setSectionVisibility] = useState<
    Record<string, boolean>
  >({});

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const isFiltering = normalizedQuery.length > 0 || onlyModified;

  const isFieldModified = useCallback(
    (key: string) => {
      if (!(key in defaults)) return false;
      return isConfigValueModified(get(values, key), defaults[key]);
    },
    [defaults, values],
  );

  const hasAnyModified = useCallback(
    (keys: readonly string[]) => keys.some((key) => isFieldModified(key)),
    [isFieldModified],
  );

  const modifiedCount = useMemo(
    () =>
      Object.keys(defaults).filter((key) =>
        isConfigValueModified(get(values, key), defaults[key]),
      ).length,
    [defaults, values],
  );

  const resetField = useCallback(
    (key: string) => {
      const target = (
        pathPrefix ? `${pathPrefix}.${key}` : key
      ) as FieldPath<FieldValues>;
      const defaultVal = defaults[key];
      const nextValue = Array.isArray(defaultVal)
        ? [...defaultVal]
        : typeof defaultVal === 'object' && defaultVal !== null
          ? { ...(defaultVal as Record<string, unknown>) }
          : defaultVal;
      setValue(target, nextValue, {
        shouldDirty: true,
        shouldTouch: true,
        shouldValidate: true,
      });
    },
    [defaults, pathPrefix, setValue],
  );

  const registerDisclosure = useCallback((id: string, defaultOpen: boolean) => {
    setRegisteredDisclosures((prev) =>
      prev.includes(id) ? prev : [...prev, id],
    );
    if (defaultOpen) {
      setOpenDisclosures((prev) => {
        if (prev.has(id)) return prev;
        const next = new Set(prev);
        next.add(id);
        return next;
      });
    }
    return () => {
      setRegisteredDisclosures((prev) => prev.filter((item) => item !== id));
      setOpenDisclosures((prev) => {
        if (!prev.has(id)) return prev;
        const next = new Set(prev);
        next.delete(id);
        return next;
      });
    };
  }, []);

  const setDisclosureOpen = useCallback((id: string, open: boolean) => {
    setOpenDisclosures((prev) => {
      const has = prev.has(id);
      if (has === open) return prev;
      const next = new Set(prev);
      if (open) next.add(id);
      else next.delete(id);
      return next;
    });
  }, []);

  const expandAllDisclosures = useCallback(() => {
    setOpenDisclosures(new Set(registeredDisclosures));
  }, [registeredDisclosures]);

  const collapseAllDisclosures = useCallback(() => {
    setOpenDisclosures(new Set());
  }, []);

  const reportSectionVisibility = useCallback(
    (id: string, visible: boolean | null) => {
      setSectionVisibility((prev) => {
        if (visible === null) {
          if (!(id in prev)) return prev;
          const { [id]: _removed, ...rest } = prev;
          return rest;
        }
        return prev[id] === visible ? prev : { ...prev, [id]: visible };
      });
    },
    [],
  );

  const clearFilters = useCallback(() => {
    setSearchQuery('');
    setOnlyModified(false);
  }, []);

  const contextValue = useMemo<ProcessorFormContextValue>(
    () => ({
      pathPrefix,
      defaults,
      values,
      isReadOnly: Boolean(disabled),
      searchQuery,
      setSearchQuery,
      onlyModified,
      setOnlyModified,
      isFiltering,
      modifiedCount,
      isFieldModified,
      hasAnyModified,
      resetField,
      openDisclosures,
      disclosureCount: registeredDisclosures.length,
      registerDisclosure,
      setDisclosureOpen,
      expandAllDisclosures,
      collapseAllDisclosures,
      reportSectionVisibility,
      clearFilters,
    }),
    [
      pathPrefix,
      defaults,
      values,
      disabled,
      searchQuery,
      onlyModified,
      isFiltering,
      modifiedCount,
      isFieldModified,
      hasAnyModified,
      resetField,
      openDisclosures,
      registeredDisclosures.length,
      registerDisclosure,
      setDisclosureOpen,
      expandAllDisclosures,
      collapseAllDisclosures,
      reportSectionVisibility,
      clearFilters,
    ],
  );

  const reportedSections = Object.values(sectionVisibility);
  const showEmptyFilterState =
    isFiltering &&
    reportedSections.length > 0 &&
    reportedSections.every((visible) => !visible);

  return (
    <ProcessorFormContext.Provider value={contextValue}>
      <div className={cn('@container w-full space-y-4', className)}>
        {children}
        {showEmptyFilterState && (
          <div className="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-border/70 bg-card-surface px-6 py-8 text-center">
            <p className="text-sm text-muted-foreground">
              <Trans>No settings match the current filter.</Trans>
            </p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              data-preview-interactive="true"
              onClick={clearFilters}
            >
              <Trans>Clear filters</Trans>
            </Button>
          </div>
        )}
      </div>
    </ProcessorFormContext.Provider>
  );
}

/**
 * Lightweight search, modified-only filter, and expand/collapse controls for
 * multi-option processor forms.
 */
export function ProcessorOptionsToolbar() {
  const ctx = useProcessorFormContext();
  const { i18n } = useLingui();
  const searchId = useId();
  if (!ctx) return null;

  const {
    searchQuery,
    setSearchQuery,
    onlyModified,
    setOnlyModified,
    modifiedCount,
    openDisclosures,
    disclosureCount,
    expandAllDisclosures,
    collapseAllDisclosures,
  } = ctx;

  const anyOpen = openDisclosures.size > 0;

  return (
    <div
      className={cn(
        cardSurfaceVariants(),
        'flex flex-wrap items-center gap-2 p-2',
      )}
    >
      <div className="relative min-w-[160px] flex-1 max-w-xs">
        <Search
          className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
          aria-hidden="true"
        />
        <input
          id={searchId}
          type="search"
          data-preview-interactive="true"
          value={searchQuery}
          onChange={(event) => setSearchQuery(event.target.value)}
          placeholder={i18n._(msg`Filter settings...`)}
          aria-label={i18n._(msg`Filter settings`)}
          className="h-8 w-full rounded-lg border border-border/60 bg-background/80 pl-8 pr-7 text-xs text-foreground placeholder:text-muted-foreground focus:border-primary focus:bg-background focus:outline-none focus:ring-2 focus:ring-primary/20"
        />
        {searchQuery && (
          <button
            type="button"
            data-preview-interactive="true"
            onClick={() => setSearchQuery('')}
            aria-label={i18n._(msg`Clear search`)}
            className="absolute right-2 top-1/2 inline-flex size-4 -translate-y-1/2 items-center justify-center rounded-full bg-muted text-muted-foreground hover:text-foreground"
          >
            <X className="size-3" />
          </button>
        )}
      </div>

      <button
        type="button"
        data-preview-interactive="true"
        aria-pressed={onlyModified}
        onClick={() => setOnlyModified(!onlyModified)}
        className={cn(
          'inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
          onlyModified
            ? 'border-primary/40 bg-primary/10 text-primary'
            : 'border-border/60 bg-background/80 text-muted-foreground hover:bg-muted/60 hover:text-foreground',
        )}
      >
        <span
          className={cn(
            'size-1.5 rounded-full bg-primary transition-opacity',
            modifiedCount > 0 || onlyModified ? 'opacity-100' : 'opacity-35',
          )}
          aria-hidden="true"
        />
        <Trans>Modified only</Trans>
        <span className="tabular-nums font-semibold">{modifiedCount}</span>
      </button>

      <div className="ml-auto flex flex-wrap items-center gap-1.5">
        {disclosureCount > 0 && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-preview-interactive="true"
            onClick={anyOpen ? collapseAllDisclosures : expandAllDisclosures}
            className="h-8 gap-1.5 px-2.5 text-xs text-muted-foreground hover:text-foreground"
          >
            {anyOpen ? (
              <>
                <ChevronsDownUp className="size-3.5" />
                <Trans>Collapse advanced</Trans>
              </>
            ) : (
              <>
                <ChevronsUpDown className="size-3.5" />
                <Trans>Expand advanced</Trans>
              </>
            )}
          </Button>
        )}
      </div>
    </div>
  );
}

/**
 * Evaluates whether a DOM container matches the active localized search query.
 * Measures only while a search query is active so normal renders pay zero DOM
 * inspection cost.
 */
export function useLocalizedSearchMatch(
  ref: React.RefObject<HTMLElement | null>,
  query: string,
  extraKeywords?: string,
): boolean {
  const { i18n } = useLingui();
  const normalized = query.trim().toLowerCase();
  const [matched, setMatched] = useState(true);

  useLayoutEffect(() => {
    if (!normalized) {
      setMatched(true);
      return;
    }
    const text = extractFilterText(ref.current);
    const extra = (extraKeywords ?? '').toLowerCase();
    setMatched(text.includes(normalized) || extra.includes(normalized));
  }, [ref, normalized, i18n.locale, extraKeywords]);

  return !normalized || matched;
}

/** Reports a section's filter visibility to `ProcessorFormRoot` for empty-state tracking. */
export function useReportSectionVisibility(id: string, visible: boolean) {
  const ctx = useProcessorFormContext();
  const report = ctx?.reportSectionVisibility;

  useEffect(() => {
    if (!report) return;
    report(id, visible);
  }, [report, id, visible]);

  useEffect(() => {
    if (!report) return;
    return () => report(id, null);
  }, [report, id]);
}
