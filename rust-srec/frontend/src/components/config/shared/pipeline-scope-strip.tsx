import type { ReactNode } from 'react';
import { Link, useRouter } from '@tanstack/react-router';
import { ArrowUpRight, ChevronRight, Layers2 } from 'lucide-react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { Stage } from '@/api/schemas';
import { OWNER_ICONS } from '@/components/shared/owner-link';
import { formatPlatformName } from '@/lib/platform';
import { cn } from '@/lib/utils';
import type {
  EffectivePipelines,
  EffectiveStageSource,
  PipelineInheritLayer,
} from './use-effective-pipelines';

export type PipelineScopeKind =
  | 'global'
  | 'platform'
  | 'template'
  | 'template_override'
  | 'streamer';

/** Navigable target for an upstream pipeline layer (omits `own` / `none` and missing IDs). */
export type PipelineNavTarget =
  | { kind: 'global'; stage?: Stage }
  | { kind: 'platform'; id: string; stage?: Stage }
  | { kind: 'template'; id: string; stage?: Stage }
  | {
      kind: 'template_override';
      id: string;
      platformName: string;
      stage?: Stage;
    };

export function navTargetFromSource(
  source: EffectiveStageSource,
  stage?: Stage,
): PipelineNavTarget | null {
  switch (source.kind) {
    case 'global':
      return { kind: 'global', stage };
    case 'platform':
      return source.id ? { kind: 'platform', id: source.id, stage } : null;
    case 'template':
      return source.id ? { kind: 'template', id: source.id, stage } : null;
    case 'template_override':
      return source.id
        ? {
            kind: 'template_override',
            id: source.id,
            platformName: source.platformName,
            stage,
          }
        : null;
    default:
      return null;
  }
}

/**
 * Router-safe link to a pipeline configuration layer, opening on its
 * post-processing tab (and focusing `stage` when provided). Falls back to a
 * plain `<span>` when rendered outside a TanStack Router provider (such as in
 * isolated unit tests).
 */
export function PipelineSourceLink({
  target,
  className,
  title,
  children,
}: {
  target: PipelineNavTarget | null;
  className?: string;
  title?: string;
  children: ReactNode;
}) {
  const hasRouter = Boolean(useRouter({ warn: false }) as unknown);
  if (!target || !hasRouter) {
    return (
      <span className={className} title={title}>
        {children}
      </span>
    );
  }

  const stageSearch = target.stage ? { stage: target.stage } : {};
  switch (target.kind) {
    case 'global':
      return (
        <Link
          to="/config/global"
          search={stageSearch}
          className={className}
          title={title}
        >
          {children}
        </Link>
      );
    case 'platform':
      return (
        <Link
          to="/config/platforms/$platformId"
          params={{ platformId: target.id }}
          search={stageSearch}
          className={className}
          title={title}
        >
          {children}
        </Link>
      );
    case 'template':
      return (
        <Link
          to="/config/templates/$templateId"
          params={{ templateId: target.id }}
          search={stageSearch}
          className={className}
          title={title}
        >
          {children}
        </Link>
      );
    case 'template_override':
      return (
        <Link
          to="/config/templates/$templateId"
          params={{ templateId: target.id }}
          search={{ platform: target.platformName, ...stageSearch }}
          className={className}
          title={title}
        >
          {children}
        </Link>
      );
  }
}

interface HierarchyStep {
  key: string;
  label: string;
  icon: typeof OWNER_ICONS.global;
  state: 'upstream' | 'current' | 'downstream';
  target: PipelineNavTarget | null;
  title?: string;
}

function findLoadedName(
  effective: EffectivePipelines | undefined,
  kind: 'platform' | 'template',
): string | undefined {
  if (!effective) return undefined;
  for (const stage of ['segment', 'paired', 'session'] as const) {
    const src = effective[stage].source;
    if (src.kind === kind && src.name) return src.name;
    if (kind === 'template' && src.kind === 'template_override' && src.name) {
      return src.name;
    }
  }
  return undefined;
}

function scopeExplanation(scope: PipelineScopeKind): ReactNode {
  switch (scope) {
    case 'global':
      return (
        <Trans>
          Base default for platforms, templates, and streamers without
          overrides.
        </Trans>
      );
    case 'platform':
      return (
        <Trans>
          Overrides Global for this platform; empty stages inherit from Global.
        </Trans>
      );
    case 'template':
      return (
        <Trans>
          Overrides platform and Global; empty stages inherit per
          streamer&apos;s platform.
        </Trans>
      );
    case 'template_override':
      return (
        <Trans>
          Overrides this template on one platform; empty stages fall back to the
          template.
        </Trans>
      );
    case 'streamer':
      return (
        <Trans>
          Highest priority; empty stages inherit from template, platform, or
          Global.
        </Trans>
      );
  }
}

/**
 * Compact 4-layer configuration precedence strip (`Global → Platform → Template → Streamer`)
 * highlighting the current scope and linking directly to known upstream layers.
 */
export function PipelineScopeStrip({
  scope,
  inherits,
  effective,
}: {
  scope: PipelineScopeKind;
  inherits?: readonly PipelineInheritLayer[];
  effective?: EffectivePipelines;
}) {
  const { i18n } = useLingui();
  const hasRouter = Boolean(useRouter({ warn: false }) as unknown);

  const platformLayer = inherits?.find((layer) => layer.kind === 'platform');
  const templateLayer = inherits?.find((layer) => layer.kind === 'template');
  const templateOverrideLayer = inherits?.find(
    (layer) => layer.kind === 'template_override',
  );

  const platformName =
    platformLayer?.name ?? findLoadedName(effective, 'platform');
  const templateId = templateLayer?.id ?? templateOverrideLayer?.templateId;
  const templateName = findLoadedName(effective, 'template');

  const isGlobal = scope === 'global';
  const isPlatform = scope === 'platform';
  const isTemplate = scope === 'template';
  const isTemplateOverride = scope === 'template_override';
  const isStreamer = scope === 'streamer';

  const globalStep: HierarchyStep = {
    key: 'global',
    label: i18n._(msg`Global default`),
    icon: OWNER_ICONS.global,
    state: isGlobal ? 'current' : 'upstream',
    target: isGlobal ? null : { kind: 'global', stage: 'segment' },
    title: isGlobal ? undefined : i18n._(msg`Open Global post-processing`),
  };

  const platformStep: HierarchyStep = {
    key: 'platform',
    label:
      !isPlatform && platformName
        ? formatPlatformName(platformName)
        : i18n._(msg`Platform`),
    icon: OWNER_ICONS.platform,
    state: isGlobal ? 'downstream' : isPlatform ? 'current' : 'upstream',
    target:
      !isGlobal && !isPlatform && platformLayer?.id
        ? { kind: 'platform', id: platformLayer.id, stage: 'segment' }
        : null,
    title:
      !isGlobal && !isPlatform && platformLayer?.id
        ? i18n._(msg`Open platform post-processing`)
        : undefined,
  };

  const templateStep: HierarchyStep = {
    key: 'template',
    label: isStreamer && templateName ? templateName : i18n._(msg`Template`),
    icon: OWNER_ICONS.template,
    state:
      isGlobal || isPlatform
        ? 'downstream'
        : isTemplate
          ? 'current'
          : 'upstream',
    target:
      isStreamer && templateId
        ? { kind: 'template', id: templateId, stage: 'segment' }
        : null,
    title:
      isStreamer && templateId
        ? i18n._(msg`Open template post-processing`)
        : undefined,
  };

  const streamerStep: HierarchyStep = {
    key: 'streamer',
    label: i18n._(msg`Streamer`),
    icon: OWNER_ICONS.streamer,
    state: isStreamer ? 'current' : 'downstream',
    target: null,
  };

  const steps: HierarchyStep[] = isTemplateOverride
    ? [
        globalStep,
        platformStep,
        {
          ...templateStep,
          state: 'upstream',
          target: null,
        },
        {
          key: 'template_override',
          label: i18n._(msg`Platform override`),
          icon: Layers2,
          state: 'current',
          target: null,
        },
        streamerStep,
      ]
    : isStreamer && !templateId
      ? [globalStep, platformStep, streamerStep]
      : [globalStep, platformStep, templateStep, streamerStep];

  return (
    <div
      aria-label={i18n._(msg`Configuration precedence`)}
      className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 rounded-xl border border-border/50 bg-muted/20 px-3 py-2 text-[11px]"
    >
      <ol className="flex flex-wrap items-center gap-1 min-w-0">
        {steps.map((step, index) => {
          const Icon = step.icon;
          const clickable = Boolean(step.target && hasRouter);
          const pillContent = (
            <>
              <Icon className="h-3 w-3 shrink-0 opacity-80" />
              <span className="truncate max-w-[160px]">{step.label}</span>
              {clickable && (
                <ArrowUpRight className="h-2.5 w-2.5 shrink-0 opacity-60 group-hover/scope:opacity-100" />
              )}
            </>
          );

          return (
            <li
              key={step.key}
              className="inline-flex items-center gap-1 min-w-0"
            >
              {index > 0 && (
                <ChevronRight
                  aria-hidden="true"
                  className="h-3 w-3 shrink-0 text-muted-foreground/40"
                />
              )}
              {step.state === 'current' ? (
                <span
                  aria-current="step"
                  className="inline-flex items-center gap-1 rounded-md border border-primary/25 bg-primary/10 px-2 py-0.5 font-medium text-primary min-w-0"
                >
                  {pillContent}
                </span>
              ) : clickable ? (
                <PipelineSourceLink
                  target={step.target}
                  title={step.title}
                  className="group/scope inline-flex items-center gap-1 rounded-md border border-border/50 bg-background/70 px-2 py-0.5 text-muted-foreground hover:border-primary/40 hover:text-foreground transition-colors min-w-0"
                >
                  {pillContent}
                </PipelineSourceLink>
              ) : (
                <span
                  className={cn(
                    'inline-flex items-center gap-1 px-1.5 py-0.5 min-w-0',
                    step.state === 'upstream'
                      ? 'text-muted-foreground/85'
                      : 'text-muted-foreground/50',
                  )}
                >
                  {pillContent}
                </span>
              )}
            </li>
          );
        })}
      </ol>

      <p className="text-[11px] text-muted-foreground leading-snug">
        {scopeExplanation(scope)}
      </p>
    </div>
  );
}
