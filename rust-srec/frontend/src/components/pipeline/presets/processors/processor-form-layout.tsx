import {
  useEffect,
  useId,
  useMemo,
  useRef,
  type ComponentProps,
  type ComponentType,
  type ReactNode,
} from 'react';
import {
  get,
  useFormState,
  useWatch,
  type Control,
  type FieldPath,
  type FieldValues,
} from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import {
  Disclosure,
  DisclosureContent,
  DisclosureTrigger,
} from '@/components/ui/disclosure';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { cardSurfaceVariants } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { ListInput } from '@/components/ui/list-input';
import { NumberInput } from '@/components/ui/number-input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  CONFIG_DESCRIPTION,
  CONFIG_SELECT_CONTENT,
} from '@/components/config/shared/config-field';
import {
  GLOBAL_ROUTE_INHERIT,
  ProxyRoutePicker,
} from '@/components/config/shared/proxy-route-picker';
import {
  routeName,
  useSavedProxies,
} from '@/components/proxies/proxy-route-label';
import type { ProxyRoute } from '@/api/schemas/proxies';
import { Shield } from 'lucide-react';
import { cn } from '@/lib/utils';
import { TimeAnchorSchema, type TimeAnchor } from '../processor-schemas';
import {
  SectionTitleMatchProvider,
  stripPathPrefix,
  useLocalizedSearchMatch,
  useProcessorFormContext,
  useReportSectionVisibility,
  useSectionTitleMatched,
} from './processor-form-context';

type IconComponent = ComponentType<{ className?: string }>;

/** Compact input styling shared across processor configuration forms. */
export const PROCESSOR_INPUT =
  'h-9 rounded-lg border-border/60 bg-background/80 text-sm shadow-2xs transition-colors focus-visible:bg-background';

/** Compact select trigger styling matching `PROCESSOR_INPUT`. */
export const PROCESSOR_SELECT_TRIGGER =
  'w-full h-9 rounded-lg border-border/60 bg-background/80 text-sm shadow-2xs transition-colors focus-visible:bg-background';

/**
 * Container-aware 2-column Bento grid for core processor sections.
 * Hides itself cleanly when all child sections are filtered out.
 */
export function ProcessorBentoGrid({
  className,
  children,
}: {
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        'grid grid-cols-1 @3xl:grid-cols-2 gap-4 items-stretch [&:not(:has(>:not(.hidden)))]:hidden',
        className,
      )}
    >
      {children}
    </div>
  );
}

/** Bordered Bento card grouping related core fields under an icon heading. */
export function ProcessorSection({
  icon: Icon,
  iconClassName,
  title,
  fields,
  className,
  children,
}: {
  icon: IconComponent;
  iconClassName?: string;
  title: ReactNode;
  /** Schema field keys inside this section, used for "Modified only" filtering. */
  fields?: readonly string[];
  className?: string;
  children: ReactNode;
}) {
  const id = useId();
  const ctx = useProcessorFormContext();
  const containerRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  const query = ctx?.searchQuery ?? '';
  const onlyModified = ctx?.onlyModified ?? false;
  const titleMatched = useLocalizedSearchMatch(titleRef, query);
  const bodyMatched = useLocalizedSearchMatch(
    containerRef,
    query,
    fields?.join(' '),
  );
  const hasModified = !fields || !ctx || ctx.hasAnyModified(fields);
  const isVisible =
    (!onlyModified || hasModified) &&
    (!query.trim() || titleMatched || bodyMatched);

  useReportSectionVisibility(id, isVisible);

  return (
    <SectionTitleMatchProvider matched={titleMatched}>
      <section
        ref={containerRef}
        className={cn(
          cardSurfaceVariants(),
          'flex flex-col gap-3.5 p-4',
          !isVisible && 'hidden',
          className,
        )}
      >
        <div className="flex items-center gap-2 border-b border-border/50 pb-2.5">
          <Icon className={cn('size-4 shrink-0 text-primary', iconClassName)} />
          <h3
            ref={titleRef}
            className="mr-auto text-sm font-semibold tracking-tight text-foreground"
          >
            {title}
          </h3>
        </div>
        <div className="space-y-3.5">{children}</div>
      </section>
    </SectionTitleMatchProvider>
  );
}

export interface DisclosureSummaryChip {
  label: ReactNode;
  /** Highlights the chip when it reflects a non-default override. */
  modified?: boolean;
}

/**
 * Collapsible secondary/advanced configuration group with inline summary chips.
 *
 * Keeps fields mounted (`Disclosure` applies `inert` while closed) so form
 * registration and localized search work even when collapsed, and automatically
 * opens when a contained field fails validation or matches an active filter.
 */
export function ProcessorDisclosure<T extends FieldValues = FieldValues>({
  id: explicitId,
  icon: Icon,
  iconClassName,
  title,
  summary,
  fields,
  control,
  fieldPath,
  defaultOpen = false,
  className,
  children,
}: {
  id?: string;
  icon: IconComponent;
  iconClassName?: string;
  title: ReactNode;
  /** Compact chips previewing current values while collapsed. */
  summary?: readonly DisclosureSummaryChip[];
  /** Schema keys inside this panel for error dots, auto-open, and filtering. */
  fields?: ReadonlyArray<keyof T & string>;
  control?: Control<FieldValues>;
  fieldPath?: (key: keyof T & string) => string;
  defaultOpen?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const autoId = useId();
  const disclosureId = explicitId ?? autoId;
  const ctx = useProcessorFormContext();
  const containerRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLSpanElement>(null);

  const registerDisclosure = ctx?.registerDisclosure;
  const setDisclosureOpen = ctx?.setDisclosureOpen;

  useEffect(() => {
    if (!registerDisclosure) return;
    return registerDisclosure(disclosureId, defaultOpen);
  }, [registerDisclosure, disclosureId, defaultOpen]);

  const { errors, submitCount } = useFormState(
    control ? { control } : undefined,
  );
  const hasError = useMemo(() => {
    if (!fields || !fieldPath) return false;
    return fields.some((key) => Boolean(get(errors, fieldPath(key))));
  }, [errors, fields, fieldPath]);

  // Auto-open the panel when a validation error appears inside it or persists
  // across another submit attempt after the user collapsed the section.
  const prevErrorRef = useRef(false);
  const prevSubmitCountRef = useRef(submitCount);
  useEffect(() => {
    const newSubmit = submitCount !== prevSubmitCountRef.current;
    if (hasError && (!prevErrorRef.current || newSubmit) && setDisclosureOpen) {
      setDisclosureOpen(disclosureId, true);
    }
    prevErrorRef.current = hasError;
    prevSubmitCountRef.current = submitCount;
  }, [hasError, submitCount, setDisclosureOpen, disclosureId]);

  const query = ctx?.searchQuery ?? '';
  const onlyModified = ctx?.onlyModified ?? false;
  const isFiltering = ctx?.isFiltering ?? false;

  const titleMatched = useLocalizedSearchMatch(titleRef, query);
  const bodyMatched = useLocalizedSearchMatch(
    containerRef,
    query,
    fields?.join(' '),
  );
  const hasModified = !fields || !ctx || ctx.hasAnyModified(fields);
  const isVisible =
    (!onlyModified || hasModified) &&
    (!query.trim() || titleMatched || bodyMatched);

  useReportSectionVisibility(disclosureId, isVisible);

  const storedOpen = ctx ? ctx.openDisclosures.has(disclosureId) : defaultOpen;
  const effectiveOpen = isFiltering ? true : storedOpen;

  const handleOpenChange = (next: boolean) => {
    setDisclosureOpen?.(disclosureId, next);
  };

  return (
    <SectionTitleMatchProvider matched={titleMatched}>
      <div ref={containerRef} className={cn(!isVisible && 'hidden', className)}>
        <Disclosure
          open={effectiveOpen}
          onOpenChange={handleOpenChange}
          className={cn(
            cardSurfaceVariants(),
            'transition-colors',
            hasError
              ? 'border-destructive/50'
              : effectiveOpen && 'border-primary/30',
          )}
        >
          <DisclosureTrigger
            data-preview-interactive="true"
            aria-invalid={hasError || undefined}
            icon={
              <Icon
                className={cn('size-4 shrink-0 text-primary', iconClassName)}
              />
            }
            className="gap-2.5 px-4 py-3 text-sm hover:bg-muted/40 rounded-xl data-[state=open]:rounded-b-none"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span
                ref={titleRef}
                data-filter-text=""
                className="inline-flex items-center gap-2 font-semibold text-foreground"
              >
                {title}
                {hasError && (
                  <span
                    className="size-2 rounded-full bg-destructive"
                    aria-hidden="true"
                  />
                )}
              </span>
              {summary && summary.length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5">
                  {summary.map((chip, index) => (
                    <span
                      key={index}
                      className={cn(
                        'inline-flex max-w-[200px] items-center truncate rounded-md px-2 py-0.5 text-[11px] font-medium',
                        chip.modified
                          ? 'bg-primary/12 text-primary'
                          : 'bg-muted/80 text-muted-foreground',
                      )}
                    >
                      {chip.label}
                    </span>
                  ))}
                </div>
              )}
            </div>
          </DisclosureTrigger>
          <DisclosureContent className="space-y-4 border-t border-border/50 bg-muted/15 px-4 py-4">
            {children}
          </DisclosureContent>
        </Disclosure>
      </div>
    </SectionTitleMatchProvider>
  );
}

/**
 * Subtle subsection heading inside a `ProcessorSection` or `ProcessorDisclosure`,
 * grouping related fields without another bordered box.
 */
export function ProcessorSubsectionHeader({
  icon: Icon,
  children,
}: {
  icon: IconComponent;
  children: ReactNode;
}) {
  return (
    <div className="flex items-center gap-2 pb-1">
      <Icon className="size-3.5 text-muted-foreground/70" />
      <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground/80">
        {children}
      </h4>
    </div>
  );
}

/**
 * Wraps any custom field block so it participates in search highlighting and
 * "Modified only" filtering.
 */
export function ProcessorFilterField({
  fieldKeys,
  className,
  children,
}: {
  fieldKeys: readonly string[];
  className?: string;
  children: ReactNode;
}) {
  const ctx = useProcessorFormContext();
  const sectionTitleMatched = useSectionTitleMatched();
  const ref = useRef<HTMLDivElement>(null);

  const query = ctx?.searchQuery ?? '';
  const onlyModified = ctx?.onlyModified ?? false;
  const matchedText = useLocalizedSearchMatch(ref, query, fieldKeys.join(' '));
  const modified = !ctx || ctx.hasAnyModified(fieldKeys);

  const hiddenByModified = onlyModified && !modified;
  const hiddenBySearch =
    query.trim().length > 0 && !sectionTitleMatched && !matchedText;
  const highlighted =
    query.trim().length > 0 && !sectionTitleMatched && matchedText;

  return (
    <div
      ref={ref}
      className={cn(
        (hiddenByModified || hiddenBySearch) && 'hidden',
        highlighted &&
          'rounded-lg bg-primary/[0.05] p-2 -m-2 ring-1 ring-primary/25',
        className,
      )}
    >
      {children}
    </div>
  );
}

/**
 * Inline field heading with optional modified dot, tooltip hint, and 1-click
 * reset back to the processor schema default.
 */
export function ProcessorFieldLabel({
  label,
  hint,
  fieldKey,
  htmlFor,
  plain = false,
}: {
  label: ReactNode;
  hint?: ReactNode;
  /** Schema key for modified-dot indicator and inline single-field reset. */
  fieldKey?: string;
  /** Optional explicit target ID when the control does not wrap `FormControl`. */
  htmlFor?: string;
  plain?: boolean;
}) {
  const ctx = useProcessorFormContext();
  const modified = Boolean(fieldKey && ctx?.isFieldModified(fieldKey));
  const canReset = modified && Boolean(fieldKey && ctx && !ctx.isReadOnly);

  return (
    <div className="flex items-center gap-1.5 min-h-5">
      {modified && (
        <span
          className="size-1.5 shrink-0 rounded-full bg-primary"
          aria-hidden="true"
        />
      )}
      {plain ? (
        <span
          data-slot="form-label"
          className="text-xs font-medium text-foreground/90"
        >
          {label}
        </span>
      ) : (
        <FormLabel
          {...(htmlFor !== undefined ? { htmlFor } : {})}
          className="text-xs font-medium text-foreground/90"
        >
          {label}
        </FormLabel>
      )}
      {hint}
      {canReset && fieldKey && ctx && (
        <button
          type="button"
          onClick={() => ctx.resetField(fieldKey)}
          className="ml-auto inline-flex h-4.5 items-center rounded px-1.5 text-[10px] font-medium text-primary bg-primary/10 hover:bg-primary/20 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Trans context="field action">Reset</Trans>
        </button>
      )}
    </div>
  );
}

interface ProcessorFieldProps {
  control: Control<FieldValues>;
  name: FieldPath<FieldValues>;
  label: ReactNode;
  /** A `FieldHint` shown beside the label. */
  hint?: ReactNode;
  description?: ReactNode;
}

function ProcessorFieldDescription({ children }: { children?: ReactNode }) {
  return children ? (
    <FormDescription
      className={cn(CONFIG_DESCRIPTION, 'px-0 pt-0.5 leading-relaxed')}
    >
      {children}
    </FormDescription>
  ) : null;
}

/** Text input bound to a config string; reads live value via `useWatch` so resetting an optional saved field to `undefined` clears the box. */
export function ProcessorTextField({
  control,
  name,
  label,
  hint,
  description,
  footer,
  containerClassName,
  className,
  ...inputProps
}: ProcessorFieldProps & {
  /** Extra controls (e.g. quick-pick chips) hidden together with the field under filters. */
  footer?: ReactNode;
  containerClassName?: string;
} & Omit<
    ComponentProps<typeof Input>,
    'name' | 'value' | 'onChange' | 'onBlur' | 'ref'
  >) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const watchedValue = useWatch({ control, name }) as string | null | undefined;

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]} className={containerClassName}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={label}
              hint={hint}
              fieldKey={fieldKey}
            />
            <FormControl>
              <Input
                {...inputProps}
                {...field}
                value={watchedValue ?? ''}
                className={cn(PROCESSOR_INPUT, className)}
              />
            </FormControl>
            <ProcessorFieldDescription>{description}</ProcessorFieldDescription>
            {footer}
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

/** Number input bound to a config number; an emptied box stores `undefined` (see `NumberInput`). */
export function ProcessorNumberField({
  control,
  name,
  label,
  hint,
  description,
  footer,
  containerClassName,
  className,
  ...inputProps
}: ProcessorFieldProps & {
  /** Extra controls (e.g. quick-pick chips) hidden together with the field under filters. */
  footer?: ReactNode;
  containerClassName?: string;
} & Omit<ComponentProps<typeof NumberInput>, 'field'>) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]} className={containerClassName}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={label}
              hint={hint}
              fieldKey={fieldKey}
            />
            <FormControl>
              <NumberInput
                {...inputProps}
                field={field}
                className={cn(PROCESSOR_INPUT, className)}
              />
            </FormControl>
            <ProcessorFieldDescription>{description}</ProcessorFieldDescription>
            {footer}
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

/** List of strings bound to a config array; `label` may be left out where the section title names it. */
export function ProcessorListField({
  control,
  name,
  label,
  description,
  placeholder,
}: Omit<ProcessorFieldProps, 'label' | 'hint'> & {
  label?: ReactNode;
  placeholder?: string;
}) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const watchedValue = useWatch({ control, name }) as string[] | undefined;

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            {label && <ProcessorFieldLabel label={label} fieldKey={fieldKey} />}
            <FormControl>
              <ListInput
                value={Array.isArray(watchedValue) ? watchedValue : []}
                onChange={field.onChange}
                placeholder={placeholder}
              />
            </FormControl>
            <ProcessorFieldDescription>{description}</ProcessorFieldDescription>
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

/** Stands for a value of the form `{ custom: name }` in {@link ProcessorSelectField}. */
const CUSTOM_OPTION = '__custom__';

interface ProcessorSelectOption {
  value: string;
  label: ReactNode;
}

/** Select bound to a config enum. */
export function ProcessorSelectField({
  control,
  name,
  label,
  hint,
  description,
  placeholder,
  options,
}: ProcessorFieldProps & {
  placeholder?: string;
  options: readonly ProcessorSelectOption[];
}) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const value: unknown = useWatch({ control, name });
  // Some enums also take a name of the user's own, stored as `{ custom: name }`. It cannot be
  // entered here, only kept or replaced.
  const customName =
    typeof value === 'object' && value !== null && 'custom' in value
      ? String(value.custom)
      : null;
  const shownOptions = customName
    ? [{ value: CUSTOM_OPTION, label: customName }, ...options]
    : options;

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={label}
              hint={hint}
              fieldKey={fieldKey}
            />
            <Select
              onValueChange={field.onChange}
              value={
                customName
                  ? CUSTOM_OPTION
                  : typeof value === 'string'
                    ? value
                    : ''
              }
            >
              <FormControl>
                <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                  <SelectValue placeholder={placeholder} />
                </SelectTrigger>
              </FormControl>
              <SelectContent className={CONFIG_SELECT_CONTENT}>
                {shownOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <ProcessorFieldDescription>{description}</ProcessorFieldDescription>
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

/**
 * Compact switch row for processor boolean flags.
 *
 * When `danger` is set, the row stays calm while off and switches to a
 * destructive tint once armed so destructive flags stand out only when active.
 */
export function ProcessorFlagField({
  control,
  name,
  title,
  description,
  danger = false,
  disabled = false,
  checked,
  className,
}: {
  control?: Control<FieldValues>;
  name: FieldPath<FieldValues>;
  title: ReactNode;
  description?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  checked?: (value: unknown) => boolean;
  className?: string;
}) {
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const value = useWatch({ control, name });
  const armed = danger && Boolean(value);
  const modified = Boolean(ctx?.isFieldModified(fieldKey));

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FlagFormField
        control={control}
        fieldName={name}
        disabled={disabled}
        checked={checked}
        title={
          <span
            className={cn(
              'inline-flex items-center gap-1.5 text-xs font-medium',
              armed && 'text-destructive font-semibold',
            )}
          >
            {modified && (
              <span
                className={cn(
                  'size-1.5 shrink-0 rounded-full',
                  armed ? 'bg-destructive' : 'bg-primary',
                )}
                aria-hidden="true"
              />
            )}
            {title}
          </span>
        }
        description={description}
        className={cn(
          'rounded-lg px-3 py-2.5 shadow-none transition-colors',
          armed
            ? 'border-destructive/40 bg-destructive/8'
            : 'border-border/50 bg-muted/25',
          disabled && 'opacity-50',
          className,
        )}
      />
    </ProcessorFilterField>
  );
}

const TIME_ANCHOR_LABELS: Record<TimeAnchor, ReactNode> = {
  job_created: <Trans>Job creation time</Trans>,
  session_start: <Trans>Stream start time</Trans>,
};

const DEFAULT_TIME_ANCHOR_LABELS: Record<TimeAnchor, ReactNode> = {
  job_created: <Trans>Job creation time (default)</Trans>,
  session_start: <Trans>Stream start time (default)</Trans>,
};

/** Stands for an unset `time_anchor`, which the copy/move processor resolves to the time it runs. */
const EXECUTION_TIME_ANCHOR = 'execution_time';

/**
 * Picks which time the date tokens of a destination template are taken from.
 *
 * With `executionTime`, the field is optional and unset means the time the step runs, offered
 * as an extra first option; otherwise unset falls back to `defaultAnchor`.
 */
export function TimeAnchorField({
  control,
  name,
  description,
  executionTime = false,
  defaultAnchor = 'job_created',
}: Pick<ProcessorFieldProps, 'control' | 'name' | 'description'> & {
  executionTime?: boolean;
  defaultAnchor?: TimeAnchor;
}) {
  const { i18n } = useLingui();
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const watchedValue = useWatch({ control, name }) as string | null | undefined;

  return (
    <ProcessorFilterField fieldKeys={[fieldKey]}>
      <FormField
        control={control}
        name={name}
        render={({ field }) => (
          <FormItem className="gap-1.5">
            <ProcessorFieldLabel
              label={<Trans>Date placeholder anchor</Trans>}
              fieldKey={fieldKey}
            />
            <Select
              onValueChange={(value) =>
                field.onChange(
                  value === EXECUTION_TIME_ANCHOR ? undefined : value,
                )
              }
              value={
                watchedValue ?? (executionTime ? EXECUTION_TIME_ANCHOR : '')
              }
            >
              <FormControl>
                <SelectTrigger className={PROCESSOR_SELECT_TRIGGER}>
                  <SelectValue placeholder={i18n._(msg`Select date anchor`)} />
                </SelectTrigger>
              </FormControl>
              <SelectContent className={CONFIG_SELECT_CONTENT}>
                {executionTime && (
                  <SelectItem value={EXECUTION_TIME_ANCHOR}>
                    <Trans>Execution time (default)</Trans>
                  </SelectItem>
                )}
                {TimeAnchorSchema.options.map((anchor) => (
                  <SelectItem key={anchor} value={anchor}>
                    {anchor === defaultAnchor && !executionTime
                      ? DEFAULT_TIME_ANCHOR_LABELS[anchor]
                      : TIME_ANCHOR_LABELS[anchor]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <ProcessorFieldDescription>{description}</ProcessorFieldDescription>
            <FormMessage />
          </FormItem>
        )}
      />
    </ProcessorFilterField>
  );
}

/**
 * How an upload tool connects: Inherit follows the global Default proxy, as
 * platform, template and streamer proxies do not apply to uploads.
 */
export function UploadProxySection({
  control,
  name,
}: Pick<ProcessorFieldProps, 'control' | 'name'>) {
  const { i18n } = useLingui();
  const pickerId = useId();
  const ctx = useProcessorFormContext();
  const fieldKey = stripPathPrefix(name, ctx?.pathPrefix);
  const route = useWatch({ control, name }) as ProxyRoute | null | undefined;
  const { data: savedProxies } = useSavedProxies();

  const summaryChip = useMemo<DisclosureSummaryChip>(() => {
    if (!route || route.kind === 'inherit') {
      return {
        label: i18n._(msg`Follow global default`),
        modified: false,
      };
    }
    return {
      label: routeName(i18n, route, savedProxies),
      modified: true,
    };
  }, [i18n, route, savedProxies]);

  return (
    <ProcessorDisclosure
      icon={Shield}
      title={<Trans>Proxy</Trans>}
      summary={[summaryChip]}
      fields={[fieldKey]}
      control={control}
      fieldPath={() => name}
    >
      <ProcessorFilterField fieldKeys={[fieldKey]}>
        <FormField
          control={control}
          name={name}
          render={({ field }) => (
            <FormItem className="gap-1.5">
              <ProcessorFieldLabel
                label={<Trans>Proxy</Trans>}
                fieldKey={fieldKey}
                htmlFor={pickerId}
              />
              <ProxyRoutePicker
                id={pickerId}
                value={route ?? undefined}
                onChange={field.onChange}
                inherit={GLOBAL_ROUTE_INHERIT}
              />
              <ProcessorFieldDescription>
                <Trans>
                  How the upload connects. Platform and streamer proxies do not
                  apply to uploads.
                </Trans>
              </ProcessorFieldDescription>
              <FormMessage />
            </FormItem>
          )}
        />
      </ProcessorFilterField>
    </ProcessorDisclosure>
  );
}
