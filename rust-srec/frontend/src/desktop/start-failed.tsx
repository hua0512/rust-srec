import type { ReactNode } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';

import { desktopInitialState, invokeDesktop } from './bridge';
import type { BootFailureKind, BootFailurePayload } from './bridge-types';
import { FilesCard } from './files-card';
import { ProblemPage, type ProblemLabels } from './problem-page';

interface FailureCopy {
  title: ReactNode;
  lead: ReactNode;
}

function failureCopy(kind: BootFailureKind): FailureCopy {
  switch (kind) {
    case 'storage_full':
      return {
        title: <Trans>Your disk is full.</Trans>,
        lead: (
          <Trans>
            Rust-Srec needs a little space for its database before it can start.
            Free about 1 GB, then try again.
          </Trans>
        ),
      };
    case 'database_busy':
      return {
        title: <Trans>The database is in use.</Trans>,
        lead: (
          <Trans>
            Another copy of Rust-Srec or a database program has it open. Close
            it, then try again.
          </Trans>
        ),
      };
    case 'permission_denied':
      return {
        title: <Trans>Rust-Srec cannot use its files.</Trans>,
        lead: (
          <Trans>
            Your account may not read or write something in the data folder.
            Allow that, then try again.
          </Trans>
        ),
      };
    case 'database_corrupt':
      return {
        title: <Trans>The database is damaged.</Trans>,
        lead: (
          <Trans>
            Before you change anything, copy the data folder to a safe place.
            Your recordings are separate files and are still there.
          </Trans>
        ),
      };
    case 'migration_failed':
      return {
        title: <Trans>The update did not finish.</Trans>,
        lead: (
          <Trans>
            Your library could not be brought up to this version. Try again. If
            it fails again, copy the details and report the problem. Your
            recordings are not affected.
          </Trans>
        ),
      };
    case 'logging_failed':
      return {
        title: <Trans>The logs cannot be written.</Trans>,
        lead: (
          <Trans>
            Rust-Srec keeps a log from the moment it starts. Make sure that its
            log folder can be written to, then try again.
          </Trans>
        ),
      };
    case 'api_server_failed':
      return {
        title: <Trans>The app cannot reach its recorder.</Trans>,
        lead: (
          <Trans>
            They talk over a connection inside this computer, which a firewall
            or a security program may block. Allow Rust-Srec there, then try
            again.
          </Trans>
        ),
      };
    case 'service_failed':
    case 'unknown':
      return {
        title: <Trans>The recorder could not start.</Trans>,
        lead: (
          <Trans>
            Try again. If it fails again, the logs and the details below say
            what went wrong.
          </Trans>
        ),
      };
  }
}

export function useProblemLabels(again: ReactNode): ProblemLabels {
  const { i18n } = useLingui();
  return {
    again,
    quit: <Trans>Quit</Trans>,
    logs: <Trans>Logs</Trans>,
    copy: <Trans>Copy details</Trans>,
    copied: <Trans>Copied</Trans>,
    details: <Trans>Technical details</Trans>,
    failed: i18n._(msg`That did not work.`),
  };
}

export function reportLines(problem: string): string[] {
  return [
    `Rust-Srec ${desktopInitialState()?.appVersion ?? ''}`.trim(),
    problem,
    new Date().toISOString(),
  ];
}

/** The backend could not start. */
export function StartFailedPage({ failure }: { failure: BootFailurePayload }) {
  const { title, lead } = failureCopy(failure.kind);
  const labels = useProblemLabels(<Trans>Try again</Trans>);
  return (
    <ProblemPage
      state={
        desktopInitialState()?.backendMode !== 'remote' && (
          <Trans>Not recording</Trans>
        )
      }
      title={title}
      lead={lead}
      labels={labels}
      onAgain={() => invokeDesktop('restart_desktop')}
      details={failure.details}
      report={reportLines(`Start failed: ${failure.kind} (${failure.stage})`)}
      aside={<FilesCard full={failure.kind === 'storage_full'} />}
    />
  );
}
