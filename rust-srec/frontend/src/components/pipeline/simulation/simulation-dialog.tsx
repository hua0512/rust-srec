import { type ReactNode, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Plural, Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  AlertTriangle,
  FlaskConical,
  Info,
  Loader2,
  TriangleAlert,
} from 'lucide-react';
import { queryKeys } from '@/api/query-keys';
import type {
  PipelinePreviewResponse,
  PreviewPipelineRequest,
  PreviewStepRef,
} from '@/api/schemas';
import { Callout } from '@/components/shared/callout';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { formatDate } from '@/lib/datetime';
import { cn } from '@/lib/utils';
import { listSessions } from '@/server/functions/sessions';
import { simulatedStepLabel } from './labels';
import { SimulationResult } from './simulation-result';
import { draftOf, useSimulation, type SimulatedStages } from './use-simulation';

const SAMPLE_PARTS = 3;
const SAMPLE_WITH_CHAT = 'sample-with-chat';
const SAMPLE_WITHOUT_CHAT = 'sample-without-chat';

const SESSION_TIME: Intl.DateTimeFormatOptions = {
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
};

export interface SimulationDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  stages: SimulatedStages;
  /** Saved streamer whose recordings are offered; those of every streamer otherwise. */
  streamerId?: string;
  recordDanmu?: boolean;
  danmuUnsupported?: boolean;
  /** Set to false while inherited stages are still loading to avoid a premature request. */
  draftReady?: boolean;
  /**
   * The stages of `streamerId` are inherited from settings that could not be loaded, so the
   * backend has to resolve what is saved.
   */
  useSavedConfig?: boolean;
  /** Some stages inherit steps that depend on the streamer, so `stages` lacks them. */
  hasUnknownStages?: boolean;
  /** Extra controls next to the choice of stream. */
  controls?: ReactNode;
}

/**
 * Shows what the current steps, including unsaved edits, would do with each file of a recorded or
 * made-up stream, and what changes when one of them fails. Creates no jobs and touches no files.
 */
export function SimulationDialog({
  open,
  onOpenChange,
  ...body
}: SimulationDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-3xl max-h-[85vh] flex flex-col overflow-hidden">
        {open && (
          <SimulationDialogBody {...body} onClose={() => onOpenChange(false)} />
        )}
      </DialogContent>
    </Dialog>
  );
}

function SimulationDialogBody({
  stages,
  streamerId,
  recordDanmu,
  danmuUnsupported = false,
  draftReady = true,
  useSavedConfig = false,
  hasUnknownStages = false,
  controls,
  onClose,
}: Omit<SimulationDialogProps, 'open' | 'onOpenChange'> & {
  onClose: () => void;
}) {
  const { i18n } = useLingui();
  const [chosen, setChosen] = useState<string | null>(null);
  const [failing, setFailing] = useState<PreviewStepRef | null>(null);

  const sessionFilter = {
    ...(streamerId ? { streamer_id: streamerId } : {}),
    limit: 20,
  };
  const sessionsQuery = useQuery({
    queryKey: queryKeys.sessions.list(sessionFilter),
    queryFn: () => listSessions({ data: sessionFilter }),
  });
  // A session outlives its streamer, but its settings do not.
  const sessions = (sessionsQuery.data?.items ?? []).filter(
    (session) => session.streamer_id,
  );

  const canHaveChat = !danmuUnsupported && recordDanmu !== false;
  const source =
    chosen ??
    (streamerId ? sessions[0]?.id : undefined) ??
    (canHaveChat ? SAMPLE_WITH_CHAT : SAMPLE_WITHOUT_CHAT);
  const parts = SAMPLE_PARTS;
  const session = sessions.find(({ id }) => id === source);

  // The step is gone when `controls` moved the steps to another stage.
  const fail =
    failing && (useSavedConfig || stages[failing.stage].length > 0)
      ? failing
      : undefined;
  const request: PreviewPipelineRequest = {
    ...(session?.streamer_id
      ? { streamer_id: session.streamer_id, session_id: session.id }
      : {
          streamer_id: streamerId,
          sample: { parts: SAMPLE_PARTS, chat: source === SAMPLE_WITH_CHAT },
        }),
    draft: useSavedConfig ? undefined : draftOf(stages, recordDanmu),
    fail,
  };

  // A streamer's last recording is the better default, so wait to know whether there is one.
  const sourceReady = !streamerId || !sessionsQuery.isPending;
  const simulation = useSimulation(request, sourceReady && draftReady);
  const result = simulation.data;

  return (
    <>
      <DialogHeader>
        <div className="flex flex-wrap items-center gap-2 pr-6">
          <DialogTitle className="flex items-center gap-2">
            <FlaskConical className="h-4 w-4 text-primary" />
            <Trans>Simulate post-processing</Trans>
          </DialogTitle>
          <Badge variant="secondary" className="text-[11px] font-normal">
            <Trans>Dry run · nothing will be changed</Trans>
          </Badge>
        </div>
        <DialogDescription>
          <Trans>
            Shows what your current steps, including unsaved edits, would do
            with each file of a stream. Open a step to see its files.
          </Trans>
        </DialogDescription>
      </DialogHeader>

      <div className="flex flex-col sm:flex-row sm:items-center gap-2 rounded-xl border border-border/60 bg-muted/20 p-3">
        <Select value={source} onValueChange={setChosen}>
          <SelectTrigger
            className="h-8 text-xs w-full sm:w-auto sm:flex-1 min-w-0 bg-background"
            aria-label={i18n._(msg`Stream to simulate`)}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectGroup>
              <SelectLabel>
                <Trans>Sample stream</Trans>
              </SelectLabel>
              {canHaveChat && (
                <SelectItem value={SAMPLE_WITH_CHAT}>
                  <Trans>Sample: {parts} parts with chat</Trans>
                </SelectItem>
              )}
              <SelectItem value={SAMPLE_WITHOUT_CHAT}>
                <Trans>Sample: {parts} parts without chat</Trans>
              </SelectItem>
            </SelectGroup>
            {sessions.length > 0 && (
              <SelectGroup>
                <SelectLabel>
                  <Trans>Recorded streams</Trans>
                </SelectLabel>
                {sessions.map(({ id, start_time, streamer_name, title }) => (
                  <SelectItem key={id} value={id}>
                    <span className="font-medium">
                      {formatDate(i18n.locale, start_time, SESSION_TIME)}
                    </span>
                    <span className="text-muted-foreground">
                      {[streamerId ? null : streamer_name, title]
                        .filter(Boolean)
                        .map((part) => ` · ${part}`)
                        .join('')}
                    </span>
                  </SelectItem>
                ))}
              </SelectGroup>
            )}
          </SelectContent>
        </Select>
        {controls}
      </div>

      {fail && (
        <FailureNote
          failing={fail}
          result={simulation.isPlaceholderData ? undefined : result}
          onClear={() => setFailing(null)}
        />
      )}

      <div className="flex-1 min-h-0 overflow-y-auto overscroll-contain space-y-4 pr-1">
        {hasUnknownStages && !useSavedConfig && (
          <Callout tone="info" icon={Info}>
            <Trans>
              Stages that inherit their steps are left out, because they depend
              on the streamer.
            </Trans>
          </Callout>
        )}
        {sessionsQuery.isError && (
          <Callout tone="warning" icon={AlertTriangle}>
            <Trans>
              Could not load your recorded streams, so only sample streams can
              be simulated.
            </Trans>
          </Callout>
        )}
        {simulation.isError ? (
          <Callout
            tone="error"
            icon={AlertTriangle}
            title={<Trans>Simulation failed</Trans>}
          >
            {simulation.error.message}
          </Callout>
        ) : result ? (
          <div
            className={cn(
              'transition-opacity',
              simulation.isPlaceholderData && 'opacity-50',
            )}
            aria-busy={simulation.isPlaceholderData}
          >
            <SimulationResult
              result={result}
              onFail={fail ? undefined : setFailing}
            />
          </div>
        ) : (
          <div className="flex items-center justify-center gap-2 py-10 text-sm text-muted-foreground">
            <Loader2 className="h-4 w-4 animate-spin" />
            <Trans>Simulating…</Trans>
          </div>
        )}
      </div>

      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          <Trans>Close</Trans>
        </Button>
      </DialogFooter>
    </>
  );
}

/** Says which step the result assumes to fail, and how many steps that stops. */
function FailureNote({
  failing,
  result,
  onClear,
}: {
  failing: PreviewStepRef;
  /** Undefined until the result with the failure is there. */
  result: PipelinePreviewResponse | undefined;
  onClear: () => void;
}) {
  const { i18n } = useLingui();
  const steps = result?.stages.flatMap((stage) => stage.steps) ?? [];
  const step = result?.stages
    .find(({ stage }) => stage === failing.stage)
    ?.steps.find(({ id, failure }) => id === failing.step_id && failure);
  const label = step ? simulatedStepLabel(i18n, step) : failing.step_id;
  const stopped = steps.filter((candidate) => candidate.stopped).length;
  return (
    <Callout
      tone="warning"
      icon={TriangleAlert}
      title={<Trans>What you end up with if “{label}” fails</Trans>}
      role="status"
      action={
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="mt-2 h-7 text-xs"
          onClick={onClear}
        >
          <Trans>Back to the normal run</Trans>
        </Button>
      }
    >
      {result && !step ? (
        <Trans>It has nothing to do for this stream, so it cannot fail.</Trans>
      ) : stopped > 0 ? (
        <Plural
          value={stopped}
          one="# step after it is stopped."
          other="# steps after it are stopped."
        />
      ) : (
        <Trans>It stops no other step.</Trans>
      )}
    </Callout>
  );
}
