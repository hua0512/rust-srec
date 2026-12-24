import { Trans } from '@lingui/react/macro';

export interface BatchFailure {
  url: string;
  error?: string | null;
}

/** The URLs of a batch that did not go through, each with its reason. */
export function BatchFailureList({ failures }: { failures: BatchFailure[] }) {
  if (failures.length === 0) return null;
  return (
    <ul
      role="alert"
      className="max-h-40 space-y-1.5 overflow-y-auto rounded-xl border border-destructive/20 bg-destructive/8 px-2.5 py-2 text-[11px] leading-relaxed text-destructive"
    >
      {failures.map((failure, index) => (
        <li key={index} className="break-words">
          <span className="font-mono break-all">{failure.url}</span>
          <br />
          {failure.error || <Trans>Unknown error</Trans>}
        </li>
      ))}
    </ul>
  );
}
