export type AnimatedFlowStageId = 'detect' | 'record' | 'postprocess' | 'notify'
export type AnimatedFlowPollPlatformId = 'bilibili' | 'douyin' | 'twitch'
export type ConfigLayerKey = 'global' | 'platform' | 'template' | 'streamer'
export type ConfigScenarioId = 'format' | 'danmu' | 'workflow'
export type HeroChannelId = 'bilibili' | 'twitch' | 'douyin'
export type ShowcaseItemSlug =
  | 'dashboard'
  | 'player'
  | 'streamers'
  | 'session'
  | 'danmu-stats'
  | 'workflow'
  | 'jobs'
  | 'mobile'
export type PlatformId =
  | 'bilibili'
  | 'douyin'
  | 'douyu'
  | 'huya'
  | 'twitch'
  | 'soop'
  | 'bigo'
  | 'tiktok'
  | 'twitcasting'
  | 'pandatv'
  | 'picarto'
  | 'redbook'
  | 'weibo'
  | 'acfun'
export type SupportCardId = 'star' | 'sponsors' | 'contribute' | 'premium'
export type WorkflowPresetId = 'archive' | 'upload' | 'failure'
export type WorkflowNodeStatus = 'pending' | 'running' | 'done' | 'failed' | 'skipped'

export interface MermaidToolbarMessages {
  zoomIn: string
  zoomOut: string
  resetView: string
  copyCode: string
  copyCodeCopied: string
  download: string
  toggleFullscreen: string
  toggleToolbarExpand: string
  toggleToolbarCollapse: string
  renderErrorText: string
  toggleErrorDetailsText: string
  toggleErrorDetailsHideText: string
}

export interface HomeHeroBadgeMessages {
  text: string
}

export interface HomeHeroInstallMessages {
  tabsAriaLabel: string
  quickInstall: string
  copy: string
  copied: string
  copyAriaLabel: string
  copiedAriaLabel: string
}

export interface HeroChannelMessages {
  label: string
  title: string
  danmu: [string[], string[], string[]]
}

export interface HomeHeroVisualMessages {
  presetSwitchAriaLabel: string
  channels: Record<HeroChannelId, HeroChannelMessages>
  repairBadge: string
  danmuBadge: string
}

export interface ShowcaseItemMessages {
  tab: string
  caption: string
  alt: string
}

export interface HomeShowcaseMessages {
  tabsAriaLabel: string
  items: Record<ShowcaseItemSlug, ShowcaseItemMessages>
  themeToggle: {
    previewLightAria: string
    previewDarkAria: string
    switchToLight: string
    switchToDark: string
    lightboxSwitchToLight: string
    lightboxSwitchToDark: string
    dark: string
    light: string
  }
  prevScreenshotAria: string
  nextScreenshotAria: string
  zoomScreenshotAria: string
  expandScreenshotAria: string
  paginationAriaLabel: string
  viewItemAria: (tab: string) => string
  hint: string
  lightboxPrevAria: string
  lightboxNextAria: string
  lightboxCloseAria: string
}

export interface AnimatedFlowStageMessages {
  title: string
  short: string
  desc: string
  highlights: [string, string, string]
  status: string
}

export interface AnimatedFlowMessages {
  eyebrow: string
  caption: string
  pause: string
  play: string
  stagesAriaLabel: string
  stages: Record<AnimatedFlowStageId, AnimatedFlowStageMessages>
  pollPlatforms: Record<AnimatedFlowPollPlatformId, string>
  liveStatus: string
  offlineStatus: string
  ptsStatus: string
  danmuChipA: string
  danmuChipB: string
  dagLabel: string
  dagOk: string
  dagNodes: {
    remux: string
    upload: string
    clean: string
    cleanSub: string
  }
  notifyTitle: string
  notifySub: string
  notifyTime: string
}

export interface PlatformMarqueeMessages {
  filtersAriaLabel: string
  viewShowcase: string
  viewAll: string
  viewDanmu: string
  overviewLinkText: string
  danmuBadge: string
  platforms: Record<PlatformId, string>
  /**
   * Locale-relative path overrides (without the `/<locale>` prefix) for
   * platforms whose heading anchor differs from the default slug in
   * `platforms/others.md`.
   */
  platformPathOverrides?: Partial<Record<PlatformId, string>>
}

export interface TierComparisonMessages {
  community: {
    badge: string
    name: string
    desc: string
    features: string[]
    cta: string
  }
  premium: {
    badge: string
    name: string
    desc: string
    sublabel: string
    features: [string, string, string]
    teaser: string
    promise: string
    cta: string
  }
}

export interface HomeBottomCtaMessages {
  eyebrow: string
  title: string
  subtitle: string
  getStarted: string
  dockerSetup: string
  releaseNotes: string
}

export interface ConfigScenarioMessages {
  label: string
  values: Record<ConfigLayerKey, string>
}

export interface ConfigLayersMessages {
  eyebrow: string
  subtitle: string
  scenariosAriaLabel: string
  layers: Record<ConfigLayerKey, string>
  scenarios: Record<ConfigScenarioId, ConfigScenarioMessages>
  notSet: string
  badges: {
    base: string
    activeOverride: string
    overridden: string
    inherited: string
  }
  effectiveLabel: string
  sourcePrefix: string
  effectiveNote: string
}

export interface WorkflowDagMessages {
  eyebrow: string
  subtitle: string
  presetsAriaLabel: string
  replay: string
  status: Record<WorkflowNodeStatus, string>
  presets: {
    archive: {
      label: string
      summary: string
      nodes: {
        rec: { title: string }
        remux: { title: string; sub: string }
        thumb: { title: string; sub: string }
        move: { title: string }
      }
    }
    upload: {
      label: string
      summary: string
      nodes: {
        rec: { title: string }
        remux: { title: string }
        thumb: { title: string }
        upload: { title: string; sub: string }
        delete: { title: string; sub: string }
      }
    }
    failure: {
      label: string
      summary: string
      nodes: {
        rec: { title: string }
        remux: { title: string }
        thumb: { title: string }
        upload: { title: string; sub: string }
        delete: { title: string; sub: string }
      }
    }
  }
}

export interface StreamRepairMetricMessages {
  key: string
  repaired: string
  raw: string
}

export interface StreamRepairMessages {
  eyebrow: string
  subtitle: string
  modeAriaLabel: string
  modeRaw: string
  modeRepaired: string
  timelineRepaired: string
  timelineRaw: string
  pillRepaired: string
  pillRaw: string
  rawSegments: {
    s1: { label: string }
    s2: { label: string }
    s3: { ts: string; label: string }
    s4: { ts: string; label: string }
  }
  repairedSegments: {
    r1: { label: string }
    r2: { label: string }
    r3: { label: string }
  }
  metrics: {
    timestamps: StreamRepairMetricMessages
    codecStalls: StreamRepairMetricMessages
    playback: StreamRepairMetricMessages
  }
}

export interface SupportCardMessages {
  title: string
  desc: string
  cta: string
}

export interface SupportQrSectionMessages {
  wechatTitle: string
  wechatAlt: string
  wechatNote: string
  alipayTitle: string
  alipayAlt: string
  alipayNote: string
  qqTitlePrefix: string
  qqAlt: string
  qqJoin: string
  qqCopy: string
  qqCopied: string
}

export interface SupportCardsMessages {
  cards: Record<SupportCardId, SupportCardMessages>
  /** Regional QR donation & community group cards; omit when not applicable to a locale. */
  qrSection?: SupportQrSectionMessages
}

export interface DocsMessages {
  /** Subdirectory under `public/images/showcase/` holding localized UI screenshots. */
  showcaseImageLocale: string
  mermaidToolbar: MermaidToolbarMessages
  homeHeroBadge: HomeHeroBadgeMessages
  homeHeroInstall: HomeHeroInstallMessages
  homeHeroVisual: HomeHeroVisualMessages
  homeShowcase: HomeShowcaseMessages
  animatedFlow: AnimatedFlowMessages
  platformMarquee: PlatformMarqueeMessages
  tierComparison: TierComparisonMessages
  homeBottomCta: HomeBottomCtaMessages
  configLayers: ConfigLayersMessages
  workflowDag: WorkflowDagMessages
  streamRepair: StreamRepairMessages
  supportCards: SupportCardsMessages
}
