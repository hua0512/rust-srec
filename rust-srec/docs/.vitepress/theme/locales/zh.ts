import type { DocsMessages } from './types'

export const zh: DocsMessages = {
  showcaseImageLocale: 'zh-CN',

  mermaidToolbar: {
    zoomIn: '放大',
    zoomOut: '缩小',
    resetView: '重置视图',
    copyCode: '复制代码',
    copyCodeCopied: '已复制',
    download: '下载图表',
    toggleFullscreen: '切换全屏',
    toggleToolbarExpand: '展开工具栏',
    toggleToolbarCollapse: '收起工具栏',
    renderErrorText: '图表渲染失败',
    toggleErrorDetailsText: '显示详情',
    toggleErrorDetailsHideText: '隐藏详情',
  },

  homeHeroBadge: {
    text: '开源自托管 · 桌面应用 & Docker · 14+ 平台',
  },

  homeHeroInstall: {
    tabsAriaLabel: '选择安装平台',
    quickInstall: '一键安装',
    copy: '复制',
    copied: '已复制',
    copyAriaLabel: '复制安装命令',
    copiedAriaLabel: '已复制安装命令',
  },

  homeHeroVisual: {
    presetSwitchAriaLabel: '切换演示直播平台',
    channels: {
      bilibili: {
        label: 'Bilibili',
        title: '深夜合成器与原声吉他现场',
        danmu: [
          [
            '这段合成器转场太丝滑了',
            '今晚原画 60 帧清晰度拉满',
            '还好开着自动录制没错过',
            '安可再来一首！！',
          ],
          [
            '深夜限定歌回氛围感绝了',
            '弹幕护体 哈哈哈哈',
            '混音质感跟录音棚一样',
            '高能预警 前方名场面',
          ],
          [
            '求今晚歌单！',
            'Mesio 实时修复 0 丢帧太稳了',
            '录播党狂喜 弹幕也全留住了',
            '这一段必须循环播放',
          ],
        ],
      },
      twitch: {
        label: 'Twitch',
        title: 'Any% 世界纪录冲刺挑战 [AV1 1080p60]',
        danmu: [
          [
            '快了 14.2 秒！！红分了！',
            '这个极限穿墙竟然一次过了',
            '全自动录制已开启 安心看播',
            'AV1 1080p60 画面好干净',
          ],
          [
            '屏住呼吸 稳住别失误',
            '今晚有望冲进 40 分钟大关',
            '太强了 666666',
            '操作丝滑到离谱',
          ],
          [
            '最终 Boss 加油！',
            '终于不用熬夜守着手动录了',
            '新纪录稳了！',
            '弹幕一起见证历史',
          ],
        ],
      },
      douyin: {
        label: '抖音',
        title: '雨夜霓虹街头扫街实况直播',
        danmu: [
          [
            '雨夜霓虹倒影太有电影感了',
            '主播用的什么定焦镜头呀？',
            '蓝光 1440p60 码率太顶了',
            '前面那条老街拍出来肯定好看',
          ],
          [
            '下班看这个太解压了',
            '雨声和街头环境音好治愈',
            '录像和弹幕同步留档中',
            '随手一截都是壁纸',
          ],
          [
            '打卡签到！画面真稳',
            '户外移动网络也没有卡顿花屏',
            '色彩氛围调得太棒了',
            '注意防雨别淋湿相机',
          ],
        ],
      },
    },
    repairBadge: 'Mesio 实时修复 · 0 丢帧',
    danmuBadge: '弹幕同步中',
  },

  homeShowcase: {
    tabsAriaLabel: '界面预览切换',
    items: {
      dashboard: {
        tab: '仪表盘',
        caption: '一览正在进行的录制、系统健康状态、存储概览与处理任务吞吐量。',
        alt: '仪表盘：正在录制的直播与处理任务统计',
      },
      player: {
        tab: '弹幕播放器',
        caption: '内置播放器直接回放录像，弹幕与聊天记录同步叠加在画面上。',
        alt: '回放录像，弹幕在画面上滚动',
      },
      streamers: {
        tab: '主播列表',
        caption: '统一管理所有关注主播，开播时实时显示下载速度与已录大小。',
        alt: '主播列表',
      },
      session: {
        tab: '会话详情',
        caption: '查看每场直播录制的分段预览、元数据与快捷操作。',
        alt: '录制会话详情页',
      },
      'danmu-stats': {
        tab: '弹幕统计',
        caption: '查看每场直播的弹幕走势曲线、高能时段、活跃观众与高频热词。',
        alt: '会话弹幕统计',
      },
      workflow: {
        tab: '工作流编排',
        caption: '可视化拖拽编排多步骤后处理工作流：封装、封面、云端上传与清理。',
        alt: '工作流编辑器（流程图视图）',
      },
      jobs: {
        tab: '处理任务',
        caption: '实时追踪每个运行中、排队中、已完成或重试的后处理任务与日志。',
        alt: '处理任务列表',
      },
      mobile: {
        tab: '移动端',
        caption: '自适应移动端界面，在手机浏览器里随时查看录制与任务状态。',
        alt: '手机上的 Web 界面',
      },
    },
    themeToggle: {
      previewLightAria: '切换为浅色界面截图预览',
      previewDarkAria: '切换为深色界面截图预览',
      switchToLight: '切换浅色截图',
      switchToDark: '切换深色截图',
      lightboxSwitchToLight: '切换为浅色截图',
      lightboxSwitchToDark: '切换为深色截图',
      dark: '深色',
      light: '浅色',
    },
    prevScreenshotAria: '上一张',
    nextScreenshotAria: '下一张',
    zoomScreenshotAria: '放大查看',
    expandScreenshotAria: '点击放大预览图片',
    paginationAriaLabel: '截图分页',
    viewItemAria: (tab) => `查看${tab}`,
    hint: '点击放大 · ← / → 切换',
    lightboxPrevAria: '上一张',
    lightboxNextAria: '下一张',
    lightboxCloseAria: '关闭预览',
  },

  animatedFlow: {
    eyebrow: '全自动录制闭环',
    caption: '点击任意阶段查看细节，或自动轮播了解 Rust-Srec 如何接管整场直播',
    pause: '暂停',
    play: '播放',
    stagesAriaLabel: '录制生命周期阶段',
    stages: {
      detect: {
        title: '开播监测',
        short: '轮询与时间窗',
        desc: '按设定的频率与时间窗口自动监测关注的主播，在支持的平台上自动合并批量查询，并按标题关键词等规则判断是否开录。',
        highlights: ['14+ 平台支持', '时间段与关键词过滤', '批量开播检测'],
        status: '检测到开播 · 1080p60 源流就绪',
      },
      record: {
        title: '录制与实时修复',
        short: '视频流与弹幕同步',
        desc: '使用 Mesio、FFmpeg 或 Streamlink 抓取直播流，同步保存实时弹幕，并在录制过程中自动修复时间戳跳变与流卡顿。',
        highlights: ['Mesio 实时修复', '同步弹幕保存', '成品即开即播'],
        status: '正在录制 · 6.4 MB/s · 时间戳正常',
      },
      postprocess: {
        title: '工作流后处理',
        short: '自动转码与上传',
        desc: '分段或会话结束后自动触发可视化工作流：封装转码、生成封面预览、通过 rclone 上传到云盘或上传到百度网盘，仅在上游成功后才清理本地文件。',
        highlights: ['封装与封面生成', 'rclone / 百度网盘', '失败保护不误删'],
        status: '封装完成 → 上传成功 → 本地已清理',
      },
      notify: {
        title: '通知与回放',
        short: '推送与弹幕回放',
        desc: '通过 Telegram、Discord、Gotify、邮件或 Webhook 及时推送状态，并在网页端查看弹幕统计与热词、带滚动弹幕直接回放录像。',
        highlights: ['多渠道消息推送', '内置弹幕播放器', '会话弹幕统计'],
        status: '会话已归档 · 已收录 14,820 条弹幕',
      },
    },
    pollPlatforms: {
      bilibili: 'Bilibili',
      douyin: '抖音',
      twitch: 'Twitch',
    },
    liveStatus: '直播中',
    offlineStatus: '未开播',
    ptsStatus: 'PTS 00:00 → 正常',
    danmuChipA: '弹幕 · 66666 稳！',
    danmuChipB: '高能预警 · 同步写入 XML',
    dagLabel: 'DAG 工作流执行',
    dagOk: '3 / 3 完成',
    dagNodes: {
      remux: '重封装',
      upload: '上传',
      clean: '清理',
      cleanSub: '安全保护',
    },
    notifyTitle: 'Telegram · 录制已归档',
    notifySub: '1080p60 · 14,820 条弹幕已同步',
    notifyTime: '刚刚',
  },

  platformMarquee: {
    filtersAriaLabel: '筛选与切换视图',
    viewShowcase: '轮播展示',
    viewAll: '全部平台 (14)',
    viewDanmu: '支持弹幕 (9)',
    overviewLinkText: '查看所有平台配置与支持详情',
    danmuBadge: '弹幕',
    platforms: {
      bilibili: 'Bilibili',
      douyin: '抖音',
      douyu: '斗鱼',
      huya: '虎牙',
      twitch: 'Twitch',
      soop: 'SOOP',
      bigo: 'Bigo Live',
      tiktok: 'TikTok',
      twitcasting: 'Twitcasting',
      pandatv: 'PandaTV',
      picarto: 'Picarto',
      redbook: '小红书',
      weibo: '微博',
      acfun: 'AcFun',
    },
    platformPathOverrides: {
      redbook: '/platforms/others#小红书',
      weibo: '/platforms/others#微博',
    },
  },

  tierComparison: {
    community: {
      badge: '开源免费 · 永久使用',
      name: '社区版（Community）',
      desc: '完整可用的自托管直播录制与后处理套件，无功能限制、无强制订阅。',
      features: [
        '自托管桌面应用（Windows / macOS / Linux）与 Docker / NAS 部署',
        '内置 14+ 主流直播平台开播监测与录制',
        'Mesio、FFmpeg、Streamlink 多引擎与实时流修复',
        '同步弹幕录制、内置弹幕回放播放器与会话统计',
        '可视化 DAG 后处理工作流（封装、转码、封面、自定义脚本）',
        '支持 rclone 云盘与百度网盘自动上传',
        'Telegram、Discord、Gotify、邮件与 Webhook 多渠道通知',
        '完整 REST API、API 密钥与 MCP 集成',
        '内置免费批量开播检测（Bilibili、Twitch、Bigo Live）',
      ],
      cta: '立即开始免费使用',
    },
    premium: {
      badge: '尚未开放 · 敬请期待',
      name: '高级版（Premium）',
      desc: '专为大规模监控与进阶自托管场景打造的可选扩展，目前仍在开发中。',
      sublabel: '包含社区版全部功能，并带来：',
      features: [
        '面向海量频道的高效批量监测能力',
        '更多平台专属增强与深度自动化特性',
        '更多规划中的新特性 · 敬请期待',
      ],
      teaser: '完整能力与开放计划将在正式发布前揭晓',
      promise:
        '开源承诺：核心录制、流修复、弹幕、工作流与全部社区版功能将继续以 MIT / Apache-2.0 协议永久免费开源。',
      cta: '尚未开放 · 关注 GitHub 动态',
    },
  },

  homeBottomCta: {
    eyebrow: '开始使用',
    title: '准备好自动录下每一场精彩直播了吗？',
    subtitle:
      '几分钟即可在你的电脑、家用服务器或 NAS 上运行——完全开源自托管，全天候稳定录制视频与弹幕。',
    getStarted: '快速开始',
    dockerSetup: 'Docker 部署',
    releaseNotes: '更新日志',
  },

  configLayers: {
    eyebrow: '4 层配置继承模拟器',
    subtitle: '点击平台、模板或主播层切换是否覆盖，观察最终生效配置如何逐层解析',
    scenariosAriaLabel: '配置场景',
    layers: {
      global: '全局设置',
      platform: '平台设置',
      template: '模板设置',
      streamer: '主播设置',
    },
    scenarios: {
      format: {
        label: '输出格式',
        values: {
          global: 'flv（全局默认）',
          platform: 'ts（HLS 平台设置）',
          template: 'mp4（高清归档模板）',
          streamer: 'mkv（主播单独覆盖）',
        },
      },
      danmu: {
        label: '弹幕录制',
        values: {
          global: '关闭',
          platform: '开启（保存 XML 弹幕）',
          template: '开启并生成弹幕统计',
          streamer: '关闭（仅录视频）',
        },
      },
      workflow: {
        label: '上传工作流 / 代理',
        values: {
          global: '直连 · 仅保留本地文件',
          platform: '启用 HTTP 代理（跨区访问）',
          template: '代理 + 封装 → rclone 上传',
          streamer: '仅封装 → 保存到本地 NAS',
        },
      },
    },
    notSet: '未设置（继承上层）',
    badges: {
      base: '全局默认',
      activeOverride: '最终生效',
      overridden: '已被覆盖',
      inherited: '继承上层',
    },
    effectiveLabel: '最终生效值',
    sourcePrefix: '来源：',
    effectiveNote:
      '优先级从低到高：全局 → 平台 → 模板 → 主播。未设置的字段自动向下继承，修改一次模板即可批量更新关联主播。',
  },

  workflowDag: {
    eyebrow: '后处理工作流 DAG 演示',
    subtitle: '切换预设查看并行任务执行与失败保护机制',
    presetsAriaLabel: '工作流预设',
    replay: '重播',
    status: {
      pending: '等待中',
      running: '运行中',
      done: '已完成',
      failed: '失败',
      skipped: '已跳过（安全）',
    },
    presets: {
      archive: {
        label: '本地归档',
        summary: '录制完成后并行执行封装与封面生成，两步全部完成后将成品移入本地归档目录。',
        nodes: {
          rec: { title: '录制完成' },
          remux: { title: '封装 MP4', sub: '无损重封装' },
          thumb: { title: '生成封面', sub: '缩略图预览' },
          move: { title: '移入归档' },
        },
      },
      upload: {
        label: '上传并清理',
        summary:
          '封装与封面生成完成后通过 rclone 上传至云盘，确认上传成功后再自动清理本地临时文件。',
        nodes: {
          rec: { title: '录制完成' },
          remux: { title: '封装 MP4' },
          thumb: { title: '生成封面' },
          upload: { title: 'rclone 上传', sub: '云端存储' },
          delete: { title: '清理本地', sub: '释放空间' },
        },
      },
      failure: {
        label: '失败保护',
        summary:
          '当云盘上传因网络波动或凭据过期失败时，下游“清理本地”节点会自动跳过，确保录像文件绝不被误删。',
        nodes: {
          rec: { title: '录制完成' },
          remux: { title: '封装 MP4' },
          thumb: { title: '生成封面' },
          upload: { title: 'rclone 上传', sub: '网络超时失败' },
          delete: { title: '清理本地', sub: '已保留原文件' },
        },
      },
    },
  },

  streamRepair: {
    eyebrow: '实时流修复对比',
    subtitle: '切换对比原始录制流与开启 Mesio 实时修复后的播放体验',
    modeAriaLabel: '流修复模式',
    modeRaw: '未修复原始流',
    modeRepaired: '启用 Mesio 实时修复',
    timelineRepaired: '输出时间轴（00:00 → 30:00 → 60:00）',
    timelineRaw: '原始流时间轴（存在跳变与中断）',
    pillRepaired: '可正常拖动 · 时长准确',
    pillRaw: '进度条错乱 · 播放器卡顿',
    rawSegments: {
      s1: { label: '正常流数据' },
      s2: { label: '时间戳跳变' },
      s3: { ts: '卡顿 18 秒', label: '画面卡死' },
      s4: { ts: '00:00（重置）', label: '进度条无法拖动' },
    },
    repairedSegments: {
      r1: { label: '时间戳归零对齐' },
      r2: { label: '自动恢复卡顿' },
      r3: { label: '分段无缝可拖动' },
    },
    metrics: {
      timestamps: {
        key: '时间戳处理',
        repaired: '自动归零与连续重排',
        raw: '保留源流跳变与时间轴重置',
      },
      codecStalls: {
        key: '编解码切换 / 卡顿',
        repaired: '检测到参数变化自动切分新分段',
        raw: '花屏、音画不同步或无响应卡死',
      },
      playback: {
        key: '播放器兼容性',
        repaired: 'VLC / mpv / 浏览器直接拖动播放',
        raw: '时长显示异常，拖动直接跳回开头',
      },
    },
  },

  supportCards: {
    cards: {
      star: {
        title: '在 GitHub 点亮 Star',
        desc: '最简单直接的支持方式，帮助更多需要自托管直播录制工具的人发现项目。',
        cta: '前往 GitHub 仓库',
      },
      sponsors: {
        title: 'GitHub Sponsors',
        desc: '通过 GitHub Sponsors 持续赞助项目维护、新平台适配与跨平台构建发布。',
        cta: '前往 GitHub Sponsors',
      },
      contribute: {
        title: '参与贡献',
        desc: '反馈 Bug、提交 Pull Request、改进中英文文档或补充新平台解析器。',
        cta: '查看 Issues 与贡献',
      },
      premium: {
        title: '筹备中的高级版（Premium）',
        desc: '了解正在规划中的大规模批量监测扩展能力——开源核心功能将永久免费。',
        cta: '查看版本对比',
      },
    },
    qrSection: {
      wechatTitle: '微信支付',
      wechatAlt: '微信支付二维码',
      wechatNote: '微信扫码赞助项目持续开发',
      alipayTitle: '支付宝',
      alipayAlt: '支付宝二维码',
      alipayNote: '支付宝扫码赞助项目持续开发',
      qqTitlePrefix: 'QQ 交流群',
      qqAlt: 'QQ 交流群二维码',
      qqJoin: '加入群聊',
      qqCopy: '复制群号',
      qqCopied: '已复制群号',
    },
  },
}
