import {
  Activity,
  Clock,
  CheckCircle2,
  XCircle,
  AlertCircle,
  Hourglass,
  ListClock,
  CircleDashed,
  CircleDashedCheck,
  CircleX,
} from 'lucide-react';
import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type { DagStatus, DagStep, DagStepStatus, Job } from '@/api/schemas';

export interface StatusConfigItem {
  icon: React.ElementType;
  textColor: string;
  bgColor: string;
  badgeVariant: 'default' | 'secondary' | 'destructive' | 'outline';
  gradient: string;
  borderColor: string;
  surfaceBg: string;
  glow: string;
}

/**
 * What a workflow step is doing. QUEUED, RUNNING and RETRYING are not backend
 * statuses: they split a PROCESSING step by its job, which waits for a worker,
 * runs, or failed and waits for its scheduled automatic retry. FAILED_CONTINUED
 * is a FAILED step the workflow went on without.
 */
export type StepDisplayStatus =
  | DagStepStatus
  | 'QUEUED'
  | 'RUNNING'
  | 'RETRYING'
  | 'FAILED_CONTINUED'
  | OutcomeStatus;

/**
 * A COMPLETED run told apart by what it did: every input was skipped, or some were. Not backend
 * statuses; they come from the separate `outcome` field.
 */
export type OutcomeStatus = 'DONE_NOTHING_TO_DO' | 'PARTIALLY_SKIPPED';

// The job page also shows RETRYING for a FAILED workflow step job whose
// automatic retry is scheduled.
const STATUS_CONFIG: Record<DagStatus | StepDisplayStatus, StatusConfigItem> = {
  DONE_NOTHING_TO_DO: {
    icon: CircleDashed,
    textColor: 'text-muted-foreground',
    bgColor: 'bg-muted text-muted-foreground border-border',
    badgeVariant: 'secondary',
    gradient: 'from-gray-500/20 to-gray-500/5',
    borderColor: 'border-gray-500/20',
    surfaceBg: 'bg-muted/10',
    glow: 'shadow-transparent',
  },
  PARTIALLY_SKIPPED: {
    icon: CircleDashedCheck,
    textColor: 'text-emerald-600 dark:text-emerald-500',
    bgColor: 'bg-emerald-500/5 text-emerald-600 border-emerald-500/20',
    badgeVariant: 'secondary',
    gradient: 'from-emerald-500/15 to-emerald-500/5',
    borderColor: 'border-emerald-500/20',
    surfaceBg: 'bg-emerald-500/5',
    glow: 'shadow-transparent',
  },
  PENDING: {
    icon: Clock,
    textColor: 'text-muted-foreground',
    bgColor: 'bg-muted text-muted-foreground',
    badgeVariant: 'secondary',
    gradient: 'from-gray-500/20 to-gray-500/5',
    borderColor: 'border-gray-500/20',
    surfaceBg: 'bg-muted/10',
    glow: 'shadow-transparent',
  },
  PROCESSING: {
    icon: Activity,
    textColor: 'text-blue-500',
    bgColor: 'bg-blue-500/10 text-blue-500 border-blue-500/20',
    badgeVariant: 'default',
    gradient: 'from-blue-500/20 to-blue-500/5',
    borderColor: 'border-blue-500/20',
    surfaceBg: 'bg-blue-500/10',
    glow: 'shadow-blue-500/20',
  },
  COMPLETED: {
    icon: CheckCircle2,
    textColor: 'text-emerald-500',
    bgColor: 'bg-green-500/10 text-green-500 border-green-500/20',
    badgeVariant: 'secondary',
    gradient: 'from-emerald-500/20 to-emerald-500/5',
    borderColor: 'border-emerald-500/20',
    surfaceBg: 'bg-emerald-500/10',
    glow: 'shadow-emerald-500/10',
  },
  FAILED: {
    icon: XCircle,
    textColor: 'text-red-500',
    bgColor: 'bg-red-500/10 text-red-500 border-red-500/20',
    badgeVariant: 'destructive',
    gradient: 'from-red-500/20 to-red-500/5',
    borderColor: 'border-red-500/20',
    surfaceBg: 'bg-red-500/10',
    glow: 'shadow-red-500/20',
  },
  FAILED_CONTINUED: {
    icon: CircleX,
    textColor: 'text-amber-600 dark:text-amber-500',
    bgColor: 'bg-amber-500/10 text-amber-600 border-amber-500/20',
    badgeVariant: 'outline',
    gradient: 'from-amber-500/20 to-amber-500/5',
    borderColor: 'border-amber-500/20',
    surfaceBg: 'bg-amber-500/10',
    glow: 'shadow-transparent',
  },
  QUEUED: {
    icon: ListClock,
    textColor: 'text-muted-foreground',
    bgColor: 'bg-muted text-muted-foreground',
    badgeVariant: 'secondary',
    gradient: 'from-gray-500/20 to-gray-500/5',
    borderColor: 'border-gray-500/20',
    surfaceBg: 'bg-muted/10',
    glow: 'shadow-transparent',
  },
  RUNNING: {
    icon: Activity,
    textColor: 'text-blue-500',
    bgColor: 'bg-blue-500/10 text-blue-500 border-blue-500/20',
    badgeVariant: 'default',
    gradient: 'from-blue-500/20 to-blue-500/5',
    borderColor: 'border-blue-500/20',
    surfaceBg: 'bg-blue-500/10',
    glow: 'shadow-blue-500/20',
  },
  RETRYING: {
    icon: Hourglass,
    textColor: 'text-amber-500',
    bgColor: 'bg-amber-500/10 text-amber-500 border-amber-500/20',
    badgeVariant: 'outline',
    gradient: 'from-amber-500/20 to-amber-500/5',
    borderColor: 'border-amber-500/20',
    surfaceBg: 'bg-amber-500/10',
    glow: 'shadow-amber-500/20',
  },
  CANCELLED: {
    icon: AlertCircle,
    textColor: 'text-gray-500',
    bgColor: 'bg-gray-500/10 text-gray-500 border-gray-500/20',
    badgeVariant: 'secondary',
    gradient: 'from-gray-500/20 to-gray-500/5',
    borderColor: 'border-gray-500/20',
    surfaceBg: 'bg-gray-500/10',
    glow: 'shadow-transparent',
  },
  BLOCKED: {
    icon: Clock,
    textColor: 'text-muted-foreground/40',
    bgColor: 'bg-muted/5 text-muted-foreground/40',
    badgeVariant: 'outline',
    gradient: 'from-gray-500/10 to-gray-500/5',
    borderColor: 'border-white/5',
    surfaceBg: 'bg-muted/5',
    glow: 'shadow-transparent',
  },
};

export function getStatusConfig(status: string): StatusConfigItem {
  return (
    STATUS_CONFIG[status as keyof typeof STATUS_CONFIG] ?? STATUS_CONFIG.PENDING
  );
}

export function getStatusLabel(i18n: I18n, status: string): string {
  switch (status) {
    case 'BLOCKED':
      return i18n._(msg`Blocked`);
    case 'PENDING':
      return i18n._(msg`Pending`);
    case 'PROCESSING':
      return i18n._(msg`Processing`);
    case 'QUEUED':
      return i18n._(msg`Queued`);
    case 'RUNNING':
      return i18n._(msg`Running`);
    case 'COMPLETED':
      return i18n._(msg`Completed`);
    case 'FAILED':
      return i18n._(msg`Failed`);
    case 'FAILED_CONTINUED':
      return i18n._(msg`Failed, continued`);
    case 'RETRYING':
      return i18n._(msg`Retrying`);
    case 'CANCELLED':
      return i18n._(msg`Cancelled`);
    case 'DONE_NOTHING_TO_DO':
      return i18n._(msg`Done — nothing to do`);
    case 'PARTIALLY_SKIPPED':
      return i18n._(msg`Partially skipped`);
    default:
      return status;
  }
}

/**
 * `status` with a completed run's outcome applied. Runs recorded before outcomes existed have
 * none and keep showing as completed.
 */
export function withOutcome<S extends string>(
  status: S,
  outcome: string | null | undefined,
): S | OutcomeStatus {
  if (status !== 'COMPLETED') return status;
  if (outcome === 'nothing_to_do') return 'DONE_NOTHING_TO_DO';
  if (outcome === 'partially_skipped') return 'PARTIALLY_SKIPPED';
  return status;
}

/** A job's status as its pages show it. */
export function jobDisplayStatus(
  job: Pick<Job, 'status' | 'outcome' | 'retry_after'>,
): Job['status'] | OutcomeStatus | 'RETRYING' {
  // A failed workflow step waiting for its automatic retry is not finished.
  if (job.status === 'FAILED' && job.retry_after) return 'RETRYING';
  return withOutcome(job.status, job.outcome);
}

/** A workflow step's status as the workflow page shows it. */
export function stepDisplayStatus(step: DagStep): StepDisplayStatus {
  if (step.status === 'COMPLETED')
    return withOutcome(step.status, step.outcome);
  if (step.status === 'FAILED' && step.continued_after_failure)
    return 'FAILED_CONTINUED';
  if (step.status !== 'PROCESSING') return step.status;
  switch (step.job_status) {
    case 'FAILED':
      return step.retry_after != null ? 'RETRYING' : 'PROCESSING';
    case 'PENDING':
      return 'QUEUED';
    case 'PROCESSING':
      return 'RUNNING';
    default:
      return 'PROCESSING';
  }
}
