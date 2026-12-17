export interface LocaleConfig {
  code: string;
  nativeName: string;
  shortLabel: string;
  langAttr: string;
  default?: boolean;
}

export interface SiteDictionary {
  meta: {
    siteName: string;
    tagline: string;
    titleSeparator: string;
  };
  nav: {
    searchPlaceholder: string;
    searchButton: string;
    languageLabel: string;
    toggleTheme: string;
    githubLabel: string;
    menuLabel: string;
    closeMenuLabel: string;
  };
  cmdk: {
    placeholder: string;
    empty: string;
    navigateHint: string;
    selectHint: string;
    closeHint: string;
    homeItem: string;
  };
  docs: {
    onThisPage: string;
    copyMarkdown: string;
    copiedMarkdown: string;
    editOnGithub: string;
    previousPage: string;
    nextPage: string;
    fallbackBanner: string;
    fallbackLinkText: string;
    llmsLink: string;
    notFoundTitle: string;
    notFoundDesc: string;
    notFoundCta: string;
    copyCode: string;
    copiedCode: string;
    copyHeadingLink: string;
    calloutTitles: {
      info: string;
      tip: string;
      warning: string;
      danger: string;
    };
  };
  home: {
    heroBadgeLabel: string;
    heroTitle: string;
    heroTitleLead: string;
    heroTitleAccent: string;
    heroSubtitle: string;
    primaryCta: string;
    secondaryCta: string;
    githubCta: string;
    heroHighlights: Array<{
      id: 'capture' | 'danmu' | 'organize' | 'free';
      title: string;
      detail: string;
      href: string;
    }>;
    capabilities: Array<{
      id: string;
      title: string;
      details: string;
      link: string;
      linkText: string;
    }>;
    bento: {
      eyebrow: string;
      title: string;
      subtitle: string;
      repairRaw: string;
      repairFixed: string;
      repairChip: string;
      detectSchedule: string;
      detectLive: string;
      detectStandby: string;
      danmuPulseLabel: string;
      dagNodes: [string, string, string, string];
      notifyLive: string;
      deployTags: [string, string, string, string];
    };
    sections: {
      showcase: { eyebrow: string; title: string; subtitle: string };
      flow: { eyebrow: string; title: string; subtitle: string };
      platforms: { eyebrow: string; title: string; subtitle: string };
      tiers: { eyebrow: string; title: string; subtitle: string };
    };
  };
  footer: {
    license: string;
    copyright: string;
    colDocs: string;
    colResources: string;
    colCommunity: string;
    quickStart: string;
    guides: string;
    reference: string;
    operations: string;
    installation: string;
    releaseNotes: string;
    github: string;
    releases: string;
    issues: string;
    privacy: string;
    premium: string;
    donate: string;
    llms: string;
  };
  labs: {
    heroVisual: {
      switchLabel: string;
      repairBadge: string;
      danmuBadge: string;
      liveTag: string;
      presets: Array<{
        id: 'bilibili' | 'twitch' | 'douyin';
        label: string;
        accent: string;
        avatar: string;
        handle: string;
        title: string;
        metric: string;
        baseSeconds: number;
        danmu: string[][];
      }>;
    };
    showcase: {
      localeDir: string;
      tabsAria: string;
      urlPrefix: string;
      lightLabel: string;
      darkLabel: string;
      switchToLight: string;
      switchToDark: string;
      prevLabel: string;
      nextLabel: string;
      zoomLabel: string;
      closeLabel: string;
      hint: string;
      paginationAria: string;
      items: Array<{
        slug: string;
        tab: string;
        caption: string;
        alt: string;
        urlPath: string;
      }>;
    };
    flow: {
      eyebrow: string;
      caption: string;
      play: string;
      pause: string;
      tabsAria: string;
      dagLabel: string;
      dagOk: string;
      notifyTitle: string;
      notifySub: string;
      notifyTime: string;
      danmuChipA: string;
      danmuChipB: string;
      stages: Array<{
        id: 'detect' | 'record' | 'postprocess' | 'notify';
        step: string;
        title: string;
        short: string;
        desc: string;
        highlights: string[];
        status: string;
      }>;
    };
    marquee: {
      filterAria: string;
      modeShowcase: string;
      modeAll: string;
      modeDanmu: string;
      overviewLink: string;
      danmuBadge: string;
      platformNames: Record<string, string>;
    };
    tiers: {
      communityBadge: string;
      communityLicense: string;
      communityName: string;
      communityDesc: string;
      communityFeatures: string[];
      communityCta: string;
      premiumBadge: string;
      premiumStatus: string;
      premiumName: string;
      premiumDesc: string;
      premiumSublabel: string;
      premiumFeatures: string[];
      premiumAccessTitle: string;
      premiumAccessDesc: string;
      guaranteeTitle: string;
      premiumGuarantee: string;
      premiumCta: string;
    };
    bottomCta: {
      eyebrow: string;
      title: string;
      subtitle: string;
      primary: string;
      secondary: string;
      tertiary: string;
    };
    configLayers: {
      eyebrow: string;
      subtitle: string;
      scenariosAria: string;
      effectiveLabel: string;
      fromLabel: string;
      note: string;
      baseBadge: string;
      activeBadge: string;
      overriddenBadge: string;
      inheritedBadge: string;
      notSetValue: string;
      layerNames: Record<'global' | 'platform' | 'template' | 'streamer', string>;
      scenarios: Array<{
        id: string;
        label: string;
        values: Record<'global' | 'platform' | 'template' | 'streamer', string>;
        defaultEnabled: Record<'platform' | 'template' | 'streamer', boolean>;
      }>;
    };
    streamRepair: {
      eyebrow: string;
      subtitle: string;
      modeAria: string;
      rawLabel: string;
      repairedLabel: string;
      rawTimeline: string;
      repairedTimeline: string;
      rawPill: string;
      repairedPill: string;
      rawSegments: Array<{ id: string; ts: string; status: 'ok' | 'warn' | 'error'; label: string }>;
      repairedSegments: Array<{ id: string; ts: string; status: 'ok' | 'warn' | 'error'; label: string }>;
      metrics: {
        timestampsKey: string;
        timestampsRaw: string;
        timestampsRepaired: string;
        codecKey: string;
        codecRaw: string;
        codecRepaired: string;
        playerKey: string;
        playerRaw: string;
        playerRepaired: string;
      };
    };
    workflowDag: {
      eyebrow: string;
      subtitle: string;
      presetsAria: string;
      replay: string;
      statusLabels: Record<'pending' | 'running' | 'done' | 'failed' | 'skipped', string>;
      presets: Array<{
        id: 'archive' | 'upload' | 'failure';
        label: string;
        summary: string;
        maxStage: number;
        nodes: Array<{
          id: string;
          x: number;
          y: number;
          title: string;
          sub: string;
          stage: number;
        }>;
        edges: Array<{ id: string; from: string; to: string; path: string }>;
        finalStatus: Record<string, 'pending' | 'running' | 'done' | 'failed' | 'skipped'>;
      }>;
    };
    support: {
      cards: Array<{
        id: 'star' | 'sponsors' | 'contribute' | 'premium';
        title: string;
        desc: string;
        cta: string;
        href: string;
        external: boolean;
      }>;
      buyMeACoffee: {
        title: string;
        desc: string;
        cta: string;
        href: string;
      } | null;
      showDomesticSupport: boolean;
      wechatTitle: string;
      wechatNote: string;
      alipayTitle: string;
      alipayNote: string;
      qqTitle: string;
      qqGroupNumber: string;
      qqJoinLabel: string;
      qqCopyLabel: string;
      qqCopiedLabel: string;
    };
    mermaid: {
      zoomLabel: string;
      zoomInLabel: string;
      zoomOutLabel: string;
      resetZoomLabel: string;
      actualSizeLabel: string;
      panZoomHint: string;
      copyLabel: string;
      copiedLabel: string;
      closeLabel: string;
      errorLabel: string;
    };
  };
}
