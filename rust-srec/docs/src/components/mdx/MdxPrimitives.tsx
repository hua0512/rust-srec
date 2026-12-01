import {
  Children,
  createContext,
  isValidElement,
  useContext,
  useId,
  useRef,
  useState,
  type AnchorHTMLAttributes,
  type ComponentType,
  type HTMLAttributes,
  type ReactElement,
  type ReactNode,
} from 'react';
import { Link } from 'react-router';
import {
  Activity,
  AlertTriangle,
  Archive,
  ArrowRight,
  ArrowUpCircle,
  Bell,
  Box,
  Braces,
  CalendarClock,
  Check,
  ChevronRight,
  Copy,
  Cpu,
  Database,
  Download,
  ExternalLink,
  FileCode,
  FileText,
  FolderOpen,
  GitBranch,
  HardDrive,
  Hash,
  HelpCircle,
  Info,
  KeyRound,
  Layers,
  LifeBuoy,
  Lightbulb,
  MessageSquare,
  PlayCircle,
  Radio,
  Server,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Terminal,
  Workflow,
  Wrench,
} from 'lucide-react';
import { useI18n } from '../../i18n/context';
import { MermaidDiagram } from './MermaidDiagram';
import { preloadRoute } from '../../lib/preload';
import { SlidingIndicator, useSlidingIndicator } from '../Motion';

function isExternalHref(href: string): boolean {
  return /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(href);
}

function isStaticAssetHref(href: string): boolean {
  const pathOnly = href.split('#')[0].split('?')[0];
  return /\.(?:yml|yaml|sh|ps1|example|png|jpe?g|webp|svg|txt|json)$/i.test(pathOnly);
}

function withBaseUrl(href: string): string {
  const base = import.meta.env.BASE_URL || '/';
  if (base === '/' || !href.startsWith('/')) return href;
  return `${base.replace(/\/$/, '')}${href}`;
}

export function MdxAnchor({
  href = '',
  children,
  ...rest
}: AnchorHTMLAttributes<HTMLAnchorElement>) {
  const { localize } = useI18n();

  if (!href) {
    return <a {...rest}>{children}</a>;
  }

  if (href.startsWith('#')) {
    return (
      <a href={href} {...rest}>
        {children}
      </a>
    );
  }

  if (isExternalHref(href)) {
    const isMail = href.startsWith('mailto:');
    return (
      <a
        href={href}
        target={isMail ? undefined : '_blank'}
        rel={isMail ? undefined : 'noopener noreferrer'}
        {...rest}
      >
        {children}
      </a>
    );
  }

  if (isStaticAssetHref(href)) {
    return (
      <a href={withBaseUrl(href)} target="_blank" rel="noopener noreferrer" {...rest}>
        {children}
      </a>
    );
  }

  const localized = localize(href);
  return (
    <Link
      to={localized}
      onMouseEnter={() => void preloadRoute(localized)}
      onFocus={() => void preloadRoute(localized)}
      {...rest}
    >
      {children}
    </Link>
  );
}

export function DownloadLink({
  href,
  filename,
  children,
}: {
  href: string;
  filename?: string;
  children: ReactNode;
}) {
  return (
    <a
      href={withBaseUrl(href)}
      download={filename ?? ''}
      className="not-prose inline-flex items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--surface)] px-2.5 py-0.5 font-mono text-[13px] font-medium text-[var(--fg)] no-underline transition-colors hover:border-[var(--brand-line)] hover:text-[var(--brand)]"
    >
      <Download className="h-3.5 w-3.5 text-[var(--brand)]" aria-hidden="true" />
      <span>{children}</span>
    </a>
  );
}

export function Badge({
  type = 'info',
  text,
  children,
}: {
  type?: 'tip' | 'warning' | 'info' | 'danger';
  text?: string;
  children?: ReactNode;
}) {
  const styles: Record<string, string> = {
    tip: 'border-[var(--brand-line)] bg-[var(--brand-soft)] text-[var(--brand)]',
    warning: 'border-[var(--warn)]/35 bg-[var(--warn-soft)] text-[var(--warn)]',
    danger: 'border-[var(--err)]/35 bg-[var(--err-soft)] text-[var(--err)]',
    info: 'border-[var(--border)] bg-[var(--chrome)] text-[var(--muted)]',
  };

  return (
    <span
      className={`not-prose ml-1.5 inline-flex items-center rounded-md border px-2 py-0.5 align-middle font-mono text-[11px] font-semibold tracking-tight ${styles[type] ?? styles.info}`}
    >
      {text ?? children}
    </span>
  );
}

export function LegacySection({
  id,
  children,
}: {
  id: string;
  children: ReactNode;
}) {
  return (
    <div id={id} className="legacy-section not-prose">
      {children}
    </div>
  );
}

const CALLOUT_META = {
  info: {
    Icon: Info,
    box: 'border-[var(--info)]/30 bg-[var(--info-soft)]/60',
    accent: 'text-[var(--info)]',
  },
  tip: {
    Icon: Lightbulb,
    box: 'border-[var(--ok)]/30 bg-[var(--ok-soft)]/60',
    accent: 'text-[var(--ok)]',
  },
  warning: {
    Icon: AlertTriangle,
    box: 'border-[var(--warn)]/35 bg-[var(--warn-soft)]/65',
    accent: 'text-[var(--warn)]',
  },
  danger: {
    Icon: ShieldAlert,
    box: 'border-[var(--err)]/35 bg-[var(--err-soft)]/65',
    accent: 'text-[var(--err)]',
  },
} as const;

export function Callout({
  type = 'info',
  title,
  children,
}: {
  type?: 'info' | 'tip' | 'warning' | 'danger';
  title?: string;
  children: ReactNode;
}) {
  const { t } = useI18n();
  const meta = CALLOUT_META[type] ?? CALLOUT_META.info;
  const Icon = meta.Icon;
  const resolvedTitle = title || t.docs.calloutTitles[type] || t.docs.calloutTitles.info;

  return (
    <div className={`not-prose my-5 rounded-[12px] border p-4 ${meta.box}`}>
      <div className={`mb-2 flex items-center gap-2 text-[13px] font-semibold ${meta.accent}`}>
        <Icon className="h-4 w-4 shrink-0" aria-hidden="true" />
        <span>{resolvedTitle}</span>
      </div>
      <div className="mdx-callout-body space-y-2 text-[14px] leading-relaxed text-[var(--muted)] [&>p]:m-0 [&_a]:font-medium [&_a]:text-[var(--brand)] [&_a]:underline [&_a]:underline-offset-2 [&_code]:rounded [&_code]:border [&_code]:border-[var(--border)] [&_code]:bg-[var(--surface)]/90 [&_code]:px-1.5 [&_code]:py-0.5 [&_code]:font-mono [&_code]:text-[12.5px] [&_code]:text-[var(--fg)] [&_strong]:text-[var(--fg)] [&_ul]:list-disc [&_ul]:pl-5">
        {children}
      </div>
    </div>
  );
}

export function Details({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <details className="group not-prose my-5 overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_1px_2px_rgba(24,24,27,0.03)] transition-colors open:border-[var(--border-strong)]">
      <summary className="flex cursor-pointer list-none items-center gap-2 px-4 py-3 text-[14px] font-semibold text-[var(--fg)] transition-colors select-none hover:text-[var(--brand)] group-open:bg-[var(--chrome)]/45 [&::-webkit-details-marker]:hidden">
        <ChevronRight
          className="h-4 w-4 shrink-0 text-[var(--subtle)] transition-transform duration-150 group-open:rotate-90 group-open:text-[var(--brand)]"
          aria-hidden="true"
        />
        <span>{title}</span>
      </summary>
      <div className="space-y-2.5 border-t border-[var(--border)] px-4 py-3.5 text-[14px] leading-relaxed text-[var(--muted)] [&>p]:m-0 [&_a]:text-[var(--brand)] [&_a]:underline [&_code]:rounded [&_code]:border [&_code]:border-[var(--border)] [&_code]:bg-[var(--chrome)] [&_code]:px-1.5 [&_code]:py-0.5 [&_code]:font-mono [&_code]:text-[12.5px] [&_code]:text-[var(--fg)] [&_strong]:text-[var(--fg)]">
        {children}
      </div>
    </details>
  );
}

export function CodeTab({
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return <>{children}</>;
}

const CodeTabsContext = createContext(false);

export function CodeTabs({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const tabs = Children.toArray(children).filter(
    (node): node is ReactElement<{ label: string; children: ReactNode }> =>
      isValidElement(node) && typeof (node.props as { label?: unknown })?.label === 'string',
  );
  const [active, setActive] = useState(0);
  const [copied, setCopied] = useState(false);
  const panelRef = useRef<HTMLDivElement>(null);
  const idBase = useId();
  const { containerRef, indicator, ready, animated } =
    useSlidingIndicator<HTMLDivElement>(active);

  if (tabs.length === 0) return <div className="not-prose my-5">{children}</div>;

  const handleCopyActive = () => {
    const raw = panelRef.current?.querySelector('pre')?.textContent?.replace(/\n$/, '') ?? '';
    if (!raw) return;
    void navigator.clipboard?.writeText(raw);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1800);
  };

  return (
    <div className="not-prose my-5 overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
      <div className="flex items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--chrome)]/70 px-2 py-1.5">
        <div ref={containerRef} role="tablist" className="relative flex flex-wrap items-center gap-1">
          <SlidingIndicator indicator={indicator} animated={animated} className="rounded-md" />
          {tabs.map((tab, idx) => {
            const isSelected = idx === active;
            return (
              <button
                key={tab.props.label}
                type="button"
                role="tab"
                id={`${idBase}-tab-${idx}`}
                aria-selected={isSelected}
                aria-controls={`${idBase}-panel-${idx}`}
                data-tab-active={isSelected ? 'true' : undefined}
                onClick={() => {
                  setActive(idx);
                  setCopied(false);
                }}
                className={`relative z-10 cursor-pointer rounded-md px-2.5 py-1 font-mono text-[12px] font-medium transition-colors ${
                  isSelected
                    ? ready
                      ? 'text-[var(--fg)]'
                      : 'bg-[var(--surface)] text-[var(--fg)] shadow-2xs ring-1 ring-[var(--border)]'
                    : 'text-[var(--muted)] hover:text-[var(--fg)]'
                }`}
              >
                {tab.props.label}
              </button>
            );
          })}
        </div>
        <button
          type="button"
          onClick={handleCopyActive}
          aria-label={t.docs.copyCode}
          className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md px-2 py-1 font-mono text-[11px] font-medium text-[var(--muted)] transition-colors hover:bg-[var(--surface)] hover:text-[var(--fg)] active:scale-[0.97]"
        >
          {copied ? (
            <>
              <Check className="h-3 w-3 text-[var(--ok)]" aria-hidden="true" />
              <span className="text-[var(--ok)]">{t.docs.copiedCode}</span>
            </>
          ) : (
            <>
              <Copy className="h-3 w-3" aria-hidden="true" />
              <span>{t.docs.copyCode}</span>
            </>
          )}
        </button>
      </div>
      <CodeTabsContext.Provider value={true}>
        <div
          ref={panelRef}
          role="tabpanel"
          id={`${idBase}-panel-${active}`}
          aria-labelledby={`${idBase}-tab-${active}`}
          className="[&>div]:my-0 [&>div]:rounded-none [&>div]:border-0 [&>pre]:m-0"
        >
          <div key={active} className="rs-panel-in [&>div]:my-0 [&>div]:rounded-none [&>div]:border-0 [&>pre]:m-0">
            {tabs[active]?.props.children}
          </div>
        </div>
      </CodeTabsContext.Provider>
    </div>
  );
}

type DocCardTone = 'warm' | 'cool' | 'ok' | 'info' | 'warn';
type DocCardIcon = ComponentType<{ className?: string; 'aria-hidden'?: boolean }>;

const DOC_CARD_TONE_CLASSES: Record<DocCardTone, string> = {
  warm: 'bg-[var(--brand-soft)] text-[var(--brand)] ring-[var(--brand-line)]/45',
  cool: 'bg-[var(--accent-cool-soft)] text-[var(--accent-cool)] ring-[var(--accent-cool-line)]/55',
  ok: 'bg-[var(--ok-soft)] text-[var(--ok)] ring-[var(--ok)]/20',
  info: 'bg-[var(--info-soft)] text-[var(--info)] ring-[var(--info)]/20',
  warn: 'bg-[var(--warn-soft)] text-[var(--warn)] ring-[var(--warn)]/25',
};

const DOC_CARD_VISUAL_MAP: Record<string, { Icon: DocCardIcon; tone: DocCardTone }> = {
  '/getting-started/installation': { Icon: Download, tone: 'warm' },
  '/getting-started/docker': { Icon: Box, tone: 'info' },
  '/getting-started/first-recording': { Icon: PlayCircle, tone: 'ok' },
  '/getting-started/configuration': { Icon: SlidersHorizontal, tone: 'cool' },
  '/getting-started/faq': { Icon: HelpCircle, tone: 'warn' },
  '/concepts/architecture': { Icon: Layers, tone: 'cool' },
  '/development/architecture': { Icon: Layers, tone: 'cool' },
  '/concepts/configuration': { Icon: SlidersHorizontal, tone: 'warm' },
  '/guides/schedules': { Icon: CalendarClock, tone: 'info' },
  '/concepts/engines': { Icon: Cpu, tone: 'ok' },
  '/development/engines': { Icon: Cpu, tone: 'ok' },
  '/concepts/pipeline': { Icon: GitBranch, tone: 'warm' },
  '/development/pipeline': { Icon: GitBranch, tone: 'warm' },
  '/reference/workflows': { Icon: GitBranch, tone: 'warm' },
  '/concepts/notifications': { Icon: Bell, tone: 'warn' },
  '/development/notifications': { Icon: Bell, tone: 'warn' },
  '/guides/danmu': { Icon: MessageSquare, tone: 'cool' },
  '/reference/settings': { Icon: SlidersHorizontal, tone: 'warm' },
  '/reference/environment': { Icon: Terminal, tone: 'cool' },
  '/reference/filenames': { Icon: FolderOpen, tone: 'warn' },
  '/reference/configuration-overrides': { Icon: FileCode, tone: 'info' },
  '/reference/processors': { Icon: Workflow, tone: 'ok' },
  '/api': { Icon: Braces, tone: 'cool' },
  '/api/api-keys-mcp': { Icon: KeyRound, tone: 'warn' },
  '/platforms': { Icon: Radio, tone: 'info' },
  '/operations/production': { Icon: Server, tone: 'warm' },
  '/operations/storage': { Icon: HardDrive, tone: 'info' },
  '/operations/backup-restore': { Icon: Archive, tone: 'ok' },
  '/operations/monitoring': { Icon: Activity, tone: 'cool' },
  '/operations/upgrading': { Icon: ArrowUpCircle, tone: 'warn' },
  '/operations/security': { Icon: ShieldCheck, tone: 'ok' },
  '/concepts/mesio': { Icon: ShieldCheck, tone: 'ok' },
  '/operations/data-governance': { Icon: Database, tone: 'cool' },
  '/development/persistence': { Icon: Database, tone: 'cool' },
  '/operations/support': { Icon: LifeBuoy, tone: 'warm' },
  '/development/setup': { Icon: Wrench, tone: 'warm' },
  '/development/configuration': { Icon: SlidersHorizontal, tone: 'info' },
  '/development/monitoring': { Icon: Activity, tone: 'info' },
};

function resolveDocCardVisual(link: string): { Icon: DocCardIcon; tone: DocCardTone } {
  const normalized = link.split('#')[0].split('?')[0].replace(/\/+$/, '').toLowerCase();
  return DOC_CARD_VISUAL_MAP[normalized] ?? { Icon: FileText, tone: 'warm' };
}

export function DocCardGrid({
  items,
}: {
  items: Array<{ title: string; description: string; link: string }>;
}) {
  const { localize } = useI18n();

  return (
    <div className="not-prose my-6 grid grid-cols-1 gap-3.5 sm:grid-cols-2">
      {items.map((item, idx) => {
        const external = isExternalHref(item.link);
        const target = external ? item.link : localize(item.link);
        const isSpanFull =
          items.length > 2 && items.length % 2 === 1 && idx === items.length - 1;
        const { Icon, tone } = resolveDocCardVisual(item.link);

        const arrowBadge = (
          <span className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full border border-transparent bg-[var(--chrome)]/65 text-[var(--subtle)] transition-all duration-200 ease-[var(--ease-out-expo)] group-hover:border-[var(--brand-line)]/50 group-hover:bg-[var(--brand-soft)] group-hover:text-[var(--brand)]">
            {external ? (
              <ExternalLink
                className="h-3.5 w-3.5 transition-transform duration-200 group-hover:-translate-y-0.5 group-hover:translate-x-0.5"
                aria-hidden="true"
              />
            ) : (
              <ArrowRight
                className="h-3.5 w-3.5 transition-transform duration-200 group-hover:translate-x-0.5"
                aria-hidden="true"
              />
            )}
          </span>
        );

        const cardBody = (
          <>
            <span
              aria-hidden="true"
              className="pointer-events-none absolute -right-10 -top-10 h-28 w-28 rounded-full bg-[var(--brand-soft)] opacity-0 blur-2xl transition-opacity duration-300 group-hover:opacity-100"
            />
            {isSpanFull ? (
              <div className="relative flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between sm:gap-5">
                <div className="flex min-w-0 items-start gap-3.5 sm:items-center">
                  <span
                    className={`inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-xl ring-1 transition-transform duration-200 ease-[var(--ease-out-expo)] group-hover:scale-105 ${DOC_CARD_TONE_CLASSES[tone]}`}
                  >
                    <Icon className="h-[18px] w-[18px]" aria-hidden={true} />
                  </span>
                  <div className="min-w-0">
                    <div className="text-[15px] font-semibold tracking-tight text-[var(--fg)] transition-colors duration-150 group-hover:text-[var(--brand)]">
                      {item.title}
                    </div>
                    <p className="mt-1 text-[13.5px] leading-[1.6] text-[var(--muted)]">
                      {item.description}
                    </p>
                  </div>
                </div>
                <div className="flex justify-end sm:block">{arrowBadge}</div>
              </div>
            ) : (
              <div className="relative flex h-full flex-col">
                <div className="relative flex items-center justify-between gap-3">
                  <span
                    className={`inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl ring-1 transition-transform duration-200 ease-[var(--ease-out-expo)] group-hover:scale-105 ${DOC_CARD_TONE_CLASSES[tone]}`}
                  >
                    <Icon className="h-[18px] w-[18px]" aria-hidden={true} />
                  </span>
                  {arrowBadge}
                </div>
                <div className="relative mt-3.5 text-[15px] font-semibold tracking-tight text-[var(--fg)] transition-colors duration-150 group-hover:text-[var(--brand)]">
                  {item.title}
                </div>
                <p className="relative mt-1.5 text-[13.5px] leading-[1.6] text-[var(--muted)]">
                  {item.description}
                </p>
              </div>
            )}
          </>
        );

        const cardClasses = `group relative block overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--surface)] p-5 no-underline shadow-[0_1px_2px_rgba(24,24,27,0.035),0_4px_12px_-10px_rgba(24,24,27,0.08)] transition-all duration-200 ease-[var(--ease-out-expo)] hover:-translate-y-0.5 hover:border-[var(--brand-line)] hover:shadow-[0_14px_28px_-18px_rgba(212,67,21,0.22),0_4px_12px_-8px_rgba(24,24,27,0.08)] active:scale-[0.99]${
          isSpanFull ? ' sm:col-span-2' : ''
        }`;

        return external ? (
          <a
            key={item.link}
            href={target}
            target="_blank"
            rel="noopener noreferrer"
            className={cardClasses}
          >
            {cardBody}
          </a>
        ) : (
          <Link
            key={item.link}
            to={target}
            onMouseEnter={() => void preloadRoute(target)}
            onFocus={() => void preloadRoute(target)}
            className={cardClasses}
          >
            {cardBody}
          </Link>
        );
      })}
    </div>
  );
}

function HeadingWithAnchor({
  Tag,
  id,
  children,
  ...rest
}: HTMLAttributes<HTMLHeadingElement> & { Tag: 'h2' | 'h3' }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    if (!id || typeof window === 'undefined') return;
    const url = `${window.location.origin}${window.location.pathname}#${id}`;
    void navigator.clipboard?.writeText(url);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <Tag id={id} className="group relative flex items-center gap-2" {...rest}>
      <span>{children}</span>
      {id ? (
        <a
          href={`#${id}`}
          onClick={handleCopy}
          aria-label={t.docs.copyHeadingLink}
          className="not-prose inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--subtle)] opacity-0 transition-opacity hover:bg-[var(--chrome)] hover:text-[var(--brand)] group-hover:opacity-100 focus-visible:opacity-100"
        >
          {copied ? (
            <Check className="h-3.5 w-3.5 text-[var(--ok)]" aria-hidden="true" />
          ) : (
            <Hash className="h-3.5 w-3.5" aria-hidden="true" />
          )}
        </a>
      ) : null}
    </Tag>
  );
}

export function MdxH2(props: HTMLAttributes<HTMLHeadingElement>) {
  return <HeadingWithAnchor Tag="h2" {...props} />;
}

export function MdxH3(props: HTMLAttributes<HTMLHeadingElement>) {
  return <HeadingWithAnchor Tag="h3" {...props} />;
}

function extractTextFromChildren(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(extractTextFromChildren).join('');
  if (isValidElement<{ children?: ReactNode }>(node)) {
    return extractTextFromChildren(node.props.children);
  }
  return '';
}

export function MdxPre({
  children,
  className = '',
  ...rest
}: HTMLAttributes<HTMLPreElement>) {
  const { t } = useI18n();
  const inCodeTabs = useContext(CodeTabsContext);
  const [copied, setCopied] = useState(false);

  if (inCodeTabs) {
    return (
      <div className="not-prose bg-[var(--surface)]">
        <pre className={`${className} shiki`} {...rest}>
          {children}
        </pre>
      </div>
    );
  }

  let lang = '';
  const dataLang = (rest as Record<string, unknown>)['data-language'];
  if (typeof dataLang === 'string') {
    lang = dataLang;
  } else if (isValidElement<{ className?: string }>(children)) {
    const cls = children.props.className ?? '';
    const m = cls.match(/language-([a-z0-9_-]+)/i);
    if (m) lang = m[1];
  }

  const handleCopy = () => {
    const raw = extractTextFromChildren(children).replace(/\n$/, '');
    void navigator.clipboard?.writeText(raw);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1800);
  };

  return (
    <div className="not-prose group relative my-5 overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
      <div className="flex h-9 items-center justify-between border-b border-[var(--border)] bg-[var(--chrome)]/60 px-3.5">
        <span className="font-mono text-[11px] font-medium uppercase tracking-wider text-[var(--subtle)]">
          {lang || 'text'}
        </span>
        <button
          type="button"
          onClick={handleCopy}
          aria-label={t.docs.copyCode}
          className="inline-flex cursor-pointer items-center gap-1 rounded px-2 py-0.5 font-mono text-[11px] font-medium text-[var(--muted)] transition-colors hover:bg-[var(--surface)] hover:text-[var(--fg)]"
        >
          {copied ? (
            <>
              <Check className="h-3 w-3 text-[var(--ok)]" aria-hidden="true" />
              <span className="text-[var(--ok)]">{t.docs.copiedCode}</span>
            </>
          ) : (
            <>
              <Copy className="h-3 w-3" aria-hidden="true" />
              <span>{t.docs.copyCode}</span>
            </>
          )}
        </button>
      </div>
      <pre className={`${className} shiki`} {...rest}>
        {children}
      </pre>
    </div>
  );
}

export function MdxTable({ children, ...rest }: HTMLAttributes<HTMLTableElement>) {
  return (
    <div className="my-5 overflow-x-auto rounded-[12px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_1px_2px_rgba(24,24,27,0.03)]">
      <table {...rest}>{children}</table>
    </div>
  );
}

export { MermaidDiagram } from './MermaidDiagram';

export const baseMdxComponents: Record<string, ComponentType<any>> = {
  a: MdxAnchor,
  h2: MdxH2,
  h3: MdxH3,
  pre: MdxPre,
  table: MdxTable,
  Callout,
  Details,
  CodeTabs,
  CodeTab,
  DownloadLink,
  Badge,
  LegacySection,
  DocCardGrid,
  MermaidDiagram,
};
