import { useState, type ReactNode } from 'react';
import {
  Check,
  ChevronRight,
  Copy,
  FileText,
  Loader2,
  RotateCcw,
} from 'lucide-react';

import { StatePill } from '@/components/config/desktop/icon-tile';
import { errorMessage } from '@/lib/api-error';

import storm from './art/storm.svg';
import { invokeDesktop } from './bridge';
import {
  ArtPage,
  LargeButton,
  PageLead,
  PageTitle,
  TextButton,
} from './full-window';

export interface ProblemLabels {
  /** The main button. */
  again: ReactNode;
  quit: ReactNode;
  logs: ReactNode;
  copy: ReactNode;
  copied: ReactNode;
  details: ReactNode;
  /** Shown before the reason when a button did not work. */
  failed: string;
}

/**
 * Why nothing works right now, and what can be done. The texts come from the
 * caller, because a page that failed may have no translations.
 */
export function ProblemPage({
  state,
  title,
  lead,
  labels,
  onAgain,
  details,
  report,
  aside,
}: {
  state: ReactNode;
  title: ReactNode;
  lead: ReactNode;
  labels: ProblemLabels;
  onAgain: () => Promise<unknown> | void;
  /** Technical details, as the program reported them. */
  details: string;
  /** Lines to copy in front of the details. */
  report: string[];
  aside: ReactNode;
}) {
  const [pending, setPending] = useState<'again' | 'quit' | null>(null);
  const [copied, setCopied] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const run = async (action: () => Promise<unknown> | void) => {
    setProblem(null);
    try {
      await action();
    } catch (error) {
      setProblem(errorMessage(error, labels.failed));
    }
  };
  const press = async (
    name: 'again' | 'quit',
    action: () => Promise<unknown> | void,
  ) => {
    setPending(name);
    await run(action);
    setPending(null);
  };
  const copy = async () => {
    await navigator.clipboard.writeText([...report, '', details].join('\n'));
    setCopied(true);
    setTimeout(() => setCopied(false), 3_000);
  };

  return (
    <ArtPage art={storm} aside={aside}>
      {state && <StatePill tone="red">{state}</StatePill>}
      <PageTitle className="mt-4.5">{title}</PageTitle>
      <PageLead>{lead}</PageLead>
      <div className="mt-7 flex flex-wrap items-center gap-x-5 gap-y-3">
        <div className="mr-auto flex gap-2.5">
          <LargeButton
            autoFocus
            disabled={pending !== null}
            onClick={() => void press('again', onAgain)}
          >
            {pending === 'again' ? (
              <Loader2
                className="motion-safe:animate-spin"
                aria-hidden="true"
              />
            ) : (
              <RotateCcw aria-hidden="true" />
            )}
            {labels.again}
          </LargeButton>
          <LargeButton
            variant="outline"
            disabled={pending !== null}
            onClick={() =>
              void press('quit', () => invokeDesktop('quit_desktop'))
            }
          >
            {labels.quit}
          </LargeButton>
        </div>
        <TextButton
          icon={FileText}
          onClick={() =>
            void run(() =>
              invokeDesktop('open_desktop_recovery_location', {
                location: 'logs',
              }),
            )
          }
        >
          {labels.logs}
        </TextButton>
        <TextButton icon={copied ? Check : Copy} onClick={() => void run(copy)}>
          {copied ? labels.copied : labels.copy}
        </TextButton>
      </div>
      {problem && (
        <p role="alert" className="mt-4 text-sm text-destructive">
          {problem}
        </p>
      )}
      <details className="group mt-7 text-sm text-muted-foreground">
        <summary className="inline-flex cursor-pointer list-none items-center gap-1.5 rounded-sm font-medium outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50 [&::-webkit-details-marker]:hidden">
          <ChevronRight
            className="size-4 transition-transform group-open:rotate-90"
            aria-hidden="true"
          />
          {labels.details}
        </summary>
        <pre className="mt-3 max-h-56 overflow-auto rounded-xl border border-border bg-muted/40 p-3.5 font-mono text-xs leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">
          {details}
        </pre>
      </details>
    </ArtPage>
  );
}
