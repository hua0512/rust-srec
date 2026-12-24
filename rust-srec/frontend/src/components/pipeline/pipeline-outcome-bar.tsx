import {
  Cloud,
  FileOutput,
  FolderOutput,
  HelpCircle,
  Trash2,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { I18n } from '@lingui/core';
import { Badge } from '@/components/ui/badge';
import { cardSurfaceVariants } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import {
  artifactKey,
  destinationKey,
  type LocalArtifact,
  type PipelineOutcome,
  type RemovedItem,
} from './pipeline-outcome';
import type { OutputDestination } from './processor-file-effects';

function localArtifactLabel(i18n: I18n, artifact: LocalArtifact): string {
  switch (artifact.kind) {
    case 'original_video':
      return i18n._(msg`Original video`);
    case 'converted_video':
      return artifact.format
        ? i18n._(msg`Video (${artifact.format})`)
        : i18n._(msg`Converted video`);
    case 'merged_video':
      return artifact.format
        ? i18n._(msg`Merged video (${artifact.format})`)
        : i18n._(msg`Merged video`);
    case 'burned_video':
      return artifact.format
        ? i18n._(msg`Video with chat (${artifact.format})`)
        : i18n._(msg`Video with chat`);
    case 'thumbnail':
      return i18n._(msg`Thumbnail (JPG)`);
    case 'audio':
      return artifact.format
        ? i18n._(msg`Audio (${artifact.format})`)
        : i18n._(msg`Audio`);
    case 'chat_xml':
      return i18n._(msg`Chat (.xml)`);
    case 'subtitles_ass':
      return i18n._(msg`Subtitles (ASS)`);
    case 'archive':
      return i18n._(msg`Archive (${artifact.format})`);
  }
}

function destinationLabel(i18n: I18n, dest: OutputDestination): string {
  if (dest.kind === 'folder') {
    return dest.target ? dest.target : i18n._(msg`Destination folder`);
  }
  if (dest.target) {
    if (dest.service === 'baidupcs') {
      return i18n._(msg`Baidu Netdisk: ${dest.target}`);
    }
    if (dest.service === 'aliyunpan') {
      return i18n._(msg`Aliyun Drive: ${dest.target}`);
    }
    if (dest.service === 'clouddrive2') {
      return i18n._(msg`CloudDrive2: ${dest.target}`);
    }
    return dest.target;
  }
  switch (dest.service) {
    case 'baidupcs':
      return i18n._(msg`Baidu Netdisk`);
    case 'aliyunpan':
      return i18n._(msg`Aliyun Drive`);
    case 'clouddrive2':
      return 'CloudDrive2';
    case 'rship':
      return i18n._(msg`Cloud (Rship)`);
    case 'rclone':
      return i18n._(msg`Cloud (Rclone)`);
  }
}

function removedItemLabel(i18n: I18n, item: RemovedItem): string {
  switch (item) {
    case 'original_video':
      return i18n._(msg`Original video`);
    case 'source_parts':
      return i18n._(msg`Individual video parts`);
    case 'source_chat_xml':
      return i18n._(msg`Source chat (.xml)`);
    case 'source_subtitles':
      return i18n._(msg`Source subtitles (.ass)`);
    case 'local_after_upload':
      return i18n._(msg`Local copies after upload`);
    case 'local_moved_to_folder':
      return i18n._(msg`Original local files after move`);
    case 'previous_outputs':
      return i18n._(msg`Previous step's outputs`);
  }
}

/**
 * Footer bar under the lifecycle canvas summarising which files remain locally,
 * where copies are uploaded or moved, and what gets removed locally.
 */
export function PipelineOutcomeBar({
  outcome,
  hasUnknownInherited = false,
}: {
  outcome: PipelineOutcome;
  hasUnknownInherited?: boolean;
}) {
  const { i18n } = useLingui();

  if (outcome.isEmpty) {
    return (
      <div className="rounded-xl border border-border/50 bg-muted/20 px-4 py-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <FileOutput className="h-4 w-4 shrink-0 text-primary/70" />
        <span>
          {hasUnknownInherited ? (
            <Trans>
              No steps defined here — recordings follow the platform or global
              post-processing settings.
            </Trans>
          ) : (
            <Trans>
              No post-processing configured yet — original recordings stay in
              your output folder untouched.
            </Trans>
          )}
        </span>
      </div>
    );
  }

  return (
    <div className={cn(cardSurfaceVariants(), 'px-4 py-3.5 space-y-2.5')}>
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="inline-flex items-center gap-1.5 font-medium text-foreground shrink-0">
          <FileOutput className="h-3.5 w-3.5 text-primary" />
          <Trans>You end up with</Trans>
        </span>
        {outcome.keptLocal.length > 0 ? (
          outcome.keptLocal.map((artifact) => (
            <Badge
              key={artifactKey(artifact)}
              variant="secondary"
              className="text-[11px] font-normal"
            >
              {localArtifactLabel(i18n, artifact)}
            </Badge>
          ))
        ) : outcome.destinations.length > 0 ? (
          <span className="text-muted-foreground">
            <Trans>No local copies left</Trans>
          </span>
        ) : null}

        {outcome.destinations.map((dest) => {
          const Icon = dest.kind === 'cloud' ? Cloud : FolderOutput;
          return (
            <Badge
              key={destinationKey(dest)}
              variant="outline"
              className="text-[11px] font-normal gap-1 border-sky-500/30 bg-sky-500/5 text-sky-700 dark:text-sky-300"
            >
              <Icon className="h-3 w-3 shrink-0" />
              <span>→ {destinationLabel(i18n, dest)}</span>
            </Badge>
          );
        })}

        {outcome.hasCustomCommand && (
          <Badge
            variant="outline"
            className="text-[11px] font-normal gap-1 border-dashed text-muted-foreground"
          >
            <HelpCircle className="h-3 w-3 shrink-0" />
            <Trans>Plus custom command output</Trans>
          </Badge>
        )}
      </div>

      {outcome.removedLocally.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 text-xs pt-2 border-t border-border/40">
          <span className="inline-flex items-center gap-1.5 font-medium text-destructive shrink-0">
            <Trash2 className="h-3.5 w-3.5" />
            <Trans>Removed locally</Trans>
          </span>
          {outcome.removedLocally.map((item) => (
            <Badge
              key={item}
              variant="outline"
              className="text-[11px] font-normal border-destructive/30 bg-destructive/5 text-destructive"
            >
              {removedItemLabel(i18n, item)}
            </Badge>
          ))}
        </div>
      )}
    </div>
  );
}
