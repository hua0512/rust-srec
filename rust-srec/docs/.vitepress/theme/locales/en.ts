import type { DocsMessages } from './types'

export const en: DocsMessages = {
  showcaseImageLocale: 'en',

  mermaidToolbar: {
    zoomIn: 'Zoom In',
    zoomOut: 'Zoom Out',
    resetView: 'Reset View',
    copyCode: 'Copy Code',
    copyCodeCopied: 'Copied',
    download: 'Download Diagram',
    toggleFullscreen: 'Toggle Fullscreen',
    toggleToolbarExpand: 'Expand Toolbar',
    toggleToolbarCollapse: 'Collapse Toolbar',
    renderErrorText: 'Failed to render diagram',
    toggleErrorDetailsText: 'Show Details',
    toggleErrorDetailsHideText: 'Hide Details',
  },

  homeHeroBadge: {
    text: 'Open Source · Desktop & Docker · 14+ Platforms',
  },

  homeHeroInstall: {
    tabsAriaLabel: 'Choose install platform',
    quickInstall: 'Quick install',
    copy: 'Copy',
    copied: 'Copied',
    copyAriaLabel: 'Copy install command',
    copiedAriaLabel: 'Install command copied',
  },

  homeHeroVisual: {
    presetSwitchAriaLabel: 'Switch preview channel preset',
    channels: {
      bilibili: {
        label: 'Bilibili',
        title: 'Late Night Synth & Acoustic Session',
        danmu: [
          [
            'This synth transition is unreal',
            '60fps crystal clear tonight!',
            'Recording automatically saved? Yes!',
            'Encore please!!',
          ],
          [
            'Best late-night stream on Bilibili',
            'Chat is flying so fast',
            'Audio mix sounds studio grade',
            'GGs every time',
          ],
          [
            'Drop the playlist after live!',
            '0 dropped frames on Mesio',
            'Vibing from Tokyo',
            'Bookmarking this moment',
          ],
        ],
      },
      twitch: {
        label: 'Twitch',
        title: 'Any% World Record Attempts [AV1 1080p60]',
        danmu: [
          [
            '-14.2s gold split!!',
            'NO WAY THAT SKIP LANDED',
            'Clip it!! Archive is safe',
            'H.265 / AV1 looking crisp',
          ],
          [
            'Chat hold your breath',
            'Sub-40 pace is real tonight',
            'Lets goooo!!',
            'Cleanest movement I have seen',
          ],
          [
            'Good luck on final boss',
            'Never missing WR runs again',
            'PB incoming!',
            'Insane consistency',
          ],
        ],
      },
      douyin: {
        label: 'Douyin',
        title: 'Rainy Neon Street Photography Walk',
        danmu: [
          [
            'The rain reflections look cinematic',
            'What lens are you shooting on?',
            '1440p60 bitrate is spotless',
            'Walk past the neon arcade!',
          ],
          [
            'So relaxing to watch after work',
            'Love the ambient city rain audio',
            'Auto-archived with full chat',
            'Frame looks like a movie still',
          ],
          [
            'Greetings from Shanghai',
            'Zero stutter even on mobile link',
            'Colors pop so nicely',
            'Stay dry out there!',
          ],
        ],
      },
    },
    repairBadge: 'Mesio Repair · 0 Dropped',
    danmuBadge: 'Danmu Synced',
  },

  homeShowcase: {
    tabsAriaLabel: 'Interface screenshots',
    items: {
      dashboard: {
        tab: 'Dashboard',
        caption:
          'Live recordings, system health, storage overview, and pipeline throughput at a glance.',
        alt: 'Dashboard with live recordings and pipeline statistics',
      },
      player: {
        tab: 'Danmu Player',
        caption:
          'Watch recorded streams with synchronized Danmu and live chat scrolling over the video.',
        alt: 'Recording playing with chat scrolling over the video',
      },
      streamers: {
        tab: 'Streamers',
        caption:
          'Track every followed channel with live status, real-time download speed, and recorded size.',
        alt: 'Streamer list showing active and offline channels',
      },
      session: {
        tab: 'Session Detail',
        caption:
          'Inspect each recorded broadcast with playable segment previews, metadata, and file actions.',
        alt: 'A recorded session page with playable preview',
      },
      'danmu-stats': {
        tab: 'Danmu Stats',
        caption:
          'Review chat activity timelines, highlight peaks, top chatters, and top keywords per session.',
        alt: 'Chat statistics for a recorded session',
      },
      workflow: {
        tab: 'Workflow Graph',
        caption:
          'Build multi-step post-processing DAGs visually: remux, thumbnails, cloud upload, and cleanup.',
        alt: 'Workflow editor in graph view',
      },
      jobs: {
        tab: 'Pipeline Jobs',
        caption:
          'Follow every running, queued, completed, or retried processing job with live logs.',
        alt: 'Pipeline jobs list',
      },
      mobile: {
        tab: 'Mobile View',
        caption:
          'Responsive web interface lets you check live recordings and jobs from your phone.',
        alt: 'The web interface on a mobile phone',
      },
    },
    themeToggle: {
      previewLightAria: 'Preview light UI screenshot',
      previewDarkAria: 'Preview dark UI screenshot',
      switchToLight: 'Switch to light preview',
      switchToDark: 'Switch to dark preview',
      lightboxSwitchToLight: 'Switch to light preview',
      lightboxSwitchToDark: 'Switch to dark preview',
      dark: 'Dark',
      light: 'Light',
    },
    prevScreenshotAria: 'Previous screenshot',
    nextScreenshotAria: 'Next screenshot',
    zoomScreenshotAria: 'Zoom screenshot',
    expandScreenshotAria: 'Click to expand screenshot',
    paginationAriaLabel: 'Screenshot pagination',
    viewItemAria: (tab) => `View ${tab}`,
    hint: 'Click to zoom · ← / → keys',
    lightboxPrevAria: 'Previous',
    lightboxNextAria: 'Next',
    lightboxCloseAria: 'Close preview',
  },

  animatedFlow: {
    eyebrow: 'END-TO-END LIFECYCLE',
    caption:
      'Select any stage to inspect how Rust-Srec handles a broadcast from start to archive',
    pause: 'Pause',
    play: 'Play',
    stagesAriaLabel: 'Recording lifecycle stages',
    stages: {
      detect: {
        title: 'Detect Live',
        short: 'Poll & schedule',
        desc: 'Monitors every followed channel on your schedule, uses batch APIs where available, and respects filters like title keywords or active time windows.',
        highlights: ['14+ platforms', 'Time & keyword filters', 'Batch live checks'],
        status: 'Channel went live · 1080p60 stream ready',
      },
      record: {
        title: 'Record & Repair',
        short: 'Stream + Danmu',
        desc: 'Captures the live FLV/HLS stream with Mesio, FFmpeg, or Streamlink while saving synced Danmu chat and repairing broken timestamps or stalls on the fly.',
        highlights: ['Mesio live repair', 'Synced Danmu XML', 'Clean playable files'],
        status: 'Recording · 6.4 MB/s · 0 timestamp errors',
      },
      postprocess: {
        title: 'Post-Process DAG',
        short: 'Automate cleanup',
        desc: 'Runs your visual workflow graph automatically when a segment or session finishes: remux to MP4, generate thumbnails, upload via rclone or Baidu Netdisk, and clean up safely.',
        highlights: ['Remux & thumbnails', 'rclone & Baidu Netdisk', 'Failure-safe cleanup'],
        status: 'Remuxed -> Uploaded -> Local cache cleaned',
      },
      notify: {
        title: 'Notify & Replay',
        short: 'Alerts & player',
        desc: 'Sends alerts via Telegram, Discord, Gotify, Email, or Webhooks, and lets you browse sessions, review chat statistics, and replay recordings with scrolling Danmu in the web player.',
        highlights: ['Multi-channel alerts', 'Built-in Danmu player', 'Session analytics'],
        status: 'Session archived · 14,820 chat messages indexed',
      },
    },
    pollPlatforms: {
      bilibili: 'Bilibili',
      douyin: 'Douyin',
      twitch: 'Twitch',
    },
    liveStatus: 'LIVE',
    offlineStatus: 'Offline',
    ptsStatus: 'PTS 00:00 -> 100% OK',
    danmuChipA: 'Danmu · 66666 crisp!',
    danmuChipB: 'Sync · XML captured',
    dagLabel: 'DAG EXECUTION',
    dagOk: '3 / 3 OK',
    dagNodes: {
      remux: 'Remux',
      upload: 'Upload',
      clean: 'Clean',
      cleanSub: 'safe',
    },
    notifyTitle: 'Telegram · Recording Archived',
    notifySub: '1080p60 · 14,820 chat messages synced',
    notifyTime: 'now',
  },

  platformMarquee: {
    filtersAriaLabel: 'Filter and switch platform view',
    viewShowcase: 'Showcase',
    viewAll: 'All Grid (14)',
    viewDanmu: 'With Danmu (9)',
    overviewLinkText: 'View full platform guide & matrix',
    danmuBadge: 'Danmu',
    platforms: {
      bilibili: 'Bilibili',
      douyin: 'Douyin',
      douyu: 'Douyu',
      huya: 'Huya',
      twitch: 'Twitch',
      soop: 'SOOP',
      bigo: 'Bigo Live',
      tiktok: 'TikTok',
      twitcasting: 'Twitcasting',
      pandatv: 'PandaTV',
      picarto: 'Picarto',
      redbook: 'Redbook',
      weibo: 'Weibo',
      acfun: 'AcFun',
    },
    platformPathOverrides: {
      redbook: '/platforms/others#redbook-小红书',
    },
  },

  tierComparison: {
    community: {
      badge: 'Open Source · Free Forever',
      name: 'Community',
      desc: 'The complete self-hosted recording, Danmu, and workflow suite with no feature locks.',
      features: [
        'Self-hosted Desktop app (Windows, macOS, Linux) and Docker / NAS',
        'All 14+ built-in live streaming platforms out of the box',
        'Mesio, FFmpeg & Streamlink engines with real-time stream repair',
        'Synced Danmu & live chat capture, overlay replay, and session stats',
        'Visual DAG post-processing workflows (remux, transcode, thumbnails, scripts)',
        'Automated cloud uploads via rclone and Baidu Netdisk',
        'Multi-channel notifications (Telegram, Discord, Gotify, Email, Webhook)',
        'Full REST API, scoped API keys, and MCP server integration',
        'Free built-in batch live detection for Bilibili, Twitch, and Bigo Live',
      ],
      cta: 'Get Started Free',
    },
    premium: {
      badge: 'Coming Soon · Not Yet Open',
      name: 'Premium',
      desc: 'An upcoming expansion for large-scale monitoring and power users, currently in the works.',
      sublabel: 'Everything in Community, plus:',
      features: [
        'High-efficiency monitoring built for large channel fleets',
        'Exclusive platform enhancements & advanced automation',
        'More unannounced capabilities — stay tuned',
      ],
      teaser: 'Full capabilities & launch details to be revealed soon',
      promise:
        'Open-source guarantee: Core recording, stream repair, Danmu, workflows, and self-hosting stay free forever under MIT / Apache-2.0.',
      cta: 'Not Yet Open · Follow on GitHub',
    },
  },

  homeBottomCta: {
    eyebrow: 'GET STARTED',
    title: 'Ready to capture every broadcast automatically?',
    subtitle:
      'Deploy in minutes on your desktop, home server, or NAS — open source, self-hosted, and built for nonstop recording.',
    getStarted: 'Get Started',
    dockerSetup: 'Docker Setup',
    releaseNotes: 'Release Notes',
  },

  configLayers: {
    eyebrow: '4-LAYER INHERITANCE SIMULATOR',
    subtitle: 'Toggle overrides on Platform, Template, or Streamer to see which layer wins',
    scenariosAriaLabel: 'Configuration scenarios',
    layers: {
      global: 'Global',
      platform: 'Platform',
      template: 'Template',
      streamer: 'Streamer',
    },
    scenarios: {
      format: {
        label: 'Output Format',
        values: {
          global: 'flv (global default)',
          platform: 'ts (HLS platform)',
          template: 'mp4 (4K Archive template)',
          streamer: 'mkv (custom streamer override)',
        },
      },
      danmu: {
        label: 'Danmu Recording',
        values: {
          global: 'Disabled',
          platform: 'Enabled (XML chat log)',
          template: 'Enabled + Statistics',
          streamer: 'Disabled (video only)',
        },
      },
      workflow: {
        label: 'Upload Workflow / Proxy',
        values: {
          global: 'Direct · Keep local files',
          platform: 'Use HTTP Proxy (region access)',
          template: 'Proxy + Remux -> rclone upload',
          streamer: 'Remux -> Local NAS only',
        },
      },
    },
    notSet: 'Not set (inherits above)',
    badges: {
      base: 'Base',
      activeOverride: 'Active Override',
      overridden: 'Overridden',
      inherited: 'Inherited',
    },
    effectiveLabel: 'EFFECTIVE VALUE',
    sourcePrefix: 'From: ',
    effectiveNote:
      'Priority runs lowest to highest: Global → Platform → Template → Streamer. Unset fields cascade downward automatically.',
  },

  workflowDag: {
    eyebrow: 'WORKFLOW DAG SIMULATOR',
    subtitle: 'Switch presets to inspect parallel execution and failure-safe cleanup',
    presetsAriaLabel: 'Workflow presets',
    replay: 'Replay',
    status: {
      pending: 'Pending',
      running: 'Running',
      done: 'Done',
      failed: 'Failed',
      skipped: 'Skipped (Safe)',
    },
    presets: {
      archive: {
        label: 'Archive Locally',
        summary:
          'Remux and thumbnail generation run in parallel after recording ends, then the finished files are moved to your archive folder.',
        nodes: {
          rec: { title: 'Recording' },
          remux: { title: 'Remux MP4', sub: 'Lossless copy' },
          thumb: { title: 'Thumbnail', sub: 'Preview grid' },
          move: { title: 'Move to NAS' },
        },
      },
      upload: {
        label: 'Upload & Clean Up',
        summary:
          'After remuxing and thumbnail creation succeed, rclone uploads the outputs to cloud storage and only then removes local temp files.',
        nodes: {
          rec: { title: 'Recording' },
          remux: { title: 'Remux MP4' },
          thumb: { title: 'Thumbnail' },
          upload: { title: 'rclone Upload', sub: 'Cloud drive' },
          delete: { title: 'Delete Local', sub: 'Free disk' },
        },
      },
      failure: {
        label: 'Failure Safety',
        summary:
          'If cloud upload fails due to a network outage or expired token, downstream Delete Local is automatically skipped so your recording is never lost.',
        nodes: {
          rec: { title: 'Recording' },
          remux: { title: 'Remux MP4' },
          thumb: { title: 'Thumbnail' },
          upload: { title: 'rclone Upload', sub: 'Network error' },
          delete: { title: 'Delete Local', sub: 'File preserved' },
        },
      },
    },
  },

  streamRepair: {
    eyebrow: 'LIVE STREAM REPAIR COMPARISON',
    subtitle: 'Toggle between an unrepaired raw broadcast and Mesio live stream repair',
    modeAriaLabel: 'Stream repair mode',
    modeRaw: 'Unrepaired Raw Stream',
    modeRepaired: 'With Mesio Live Repair',
    timelineRepaired: 'Output Timeline (00:00 → 30:00 → 60:00)',
    timelineRaw: 'Raw Stream Timeline (Jumps & Stalls)',
    pillRepaired: 'Seekable · Accurate Duration',
    pillRaw: 'Broken Seek · Player Stalls',
    rawSegments: {
      s1: { label: 'Normal stream' },
      s2: { label: 'Timestamp jump' },
      s3: { ts: 'Stalled 18s', label: 'Frozen frame' },
      s4: { ts: '00:00 (reset)', label: 'Broken seek index' },
    },
    repairedSegments: {
      r1: { label: 'Rebased & synced' },
      r2: { label: 'Stall recovered' },
      r3: { label: 'Clean seekable part' },
    },
    metrics: {
      timestamps: {
        key: 'Timestamps',
        repaired: 'Rebased & monotonically aligned',
        raw: 'Upstream jumps & resets kept',
      },
      codecStalls: {
        key: 'Codec Change / Stalls',
        repaired: 'Auto-splits clean segments on change',
        raw: 'Corrupt frames, A/V drift, or hangs',
      },
      playback: {
        key: 'Player Playback',
        repaired: 'Opens & seeks cleanly in any player',
        raw: 'Wrong duration; seeking breaks playback',
      },
    },
  },

  supportCards: {
    cards: {
      star: {
        title: 'Star on GitHub',
        desc: 'The simplest way to support Rust-Srec and help more self-hosters discover the project.',
        cta: 'Star repository',
      },
      sponsors: {
        title: 'GitHub Sponsors',
        desc: 'Back ongoing maintenance, new platform extractors, and cross-platform builds via GitHub Sponsors.',
        cta: 'Sponsor on GitHub',
      },
      contribute: {
        title: 'Contribute',
        desc: 'Report bugs, open pull requests, help with translations, or improve documentation.',
        cta: 'Browse issues',
      },
      premium: {
        title: 'Upcoming Premium Tier',
        desc: 'See the planned high-scale batch monitoring extensions while core features stay free forever.',
        cta: 'View tier comparison',
      },
    },
  },
}
