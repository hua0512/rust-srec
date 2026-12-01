# 基础配置 {#配置}

安装完成并 [成功录制一次](./first-recording.md) 后，建议先设定以下基础默认值，再批量添加更多主播。

## 选择录制目录

打开 **设置 → 全局 → 输出文件夹**，选择一个可写的录制目录。Docker 部署在容器内使用 `/app/output`，由 Compose 映射到宿主机的 `OUTPUT_DIR`；全新的 systemd 服务安装默认使用 `/var/lib/rust-srec/output`；已有安装则会沿用数据库中保存的目录。

在输出目录结构中使用 `{streamer}/%Y-%m-%d`，可以按主播和日期自动归类录制文件；文件名模板推荐使用 `%H-%M-%S_{title}`。详见 [文件名占位符](../reference/filenames.md) 与 [存储路径](../operations/storage.md)。

## 选择引擎和录制上限

除非目标平台有特殊要求，初次使用时保留默认的 Mesio 引擎即可。各引擎的兼容性与特性对比见 [录制引擎](../concepts/engines.md)。

请根据网络带宽和磁盘写入能力，合理设置下载并发数。对于长时间直播，可以通过最大时长或分段大小上限自动切分文件。各项设置的默认值与单位见 [设置参考](../reference/settings.md)。

## 按需配置平台凭据

查阅对应的 [平台指南](../platforms/)，确认目标平台是否需要登录或 Cookie。需要时，请在对应平台页面将账号添加为账号配置：多个主播共用同一账号时，在平台层选择该账号即可；个别主播需要使用不同账号时，再在模板或主播层单独覆盖。详见 [账号配置](../concepts/configuration.md#账号配置与选择)。

## 使用模板复用设置

把共用的录制参数整理成模板，再分配给需要的主播即可避免重复配置。主播层的单独覆盖优先于模板设置。关于完整的继承顺序和修改生效时机，请参阅 [配置层级](../concepts/configuration.md)。

## 可选录制功能

- 启用 [弹幕录制与统计](../guides/danmu.md)，随视频同步保存直播弹幕与互动摘要。
- 配置 [录制时间安排](../guides/schedules.md)，按时间窗口或定时规则控制允许录制的时段。
- 创建 [工作流](../concepts/pipeline.md)，自动执行格式转换、封面生成、云盘上传与本地清理。
- 配置 [通知](../concepts/notifications.md)，在开播、录制失败或存储异常时及时接收提醒。

调整配置后，建议再进行一次实际录制，确认文件已按预期路径保存。

<LegacySection id="基础配置">

此节内容已移至 [完成第一次录制](./first-recording.md)。

</LegacySection>

<LegacySection id="添加第一个主播">

此节内容已移至 [完成第一次录制](./first-recording.md)。

</LegacySection>

<LegacySection id="全局设置">

此节内容已移至 [设置参考](../reference/settings.md#全局设置)。

</LegacySection>

<LegacySection id="文件配置-file-configuration">

此节内容已移至 [设置参考](../reference/settings.md#文件配置-file-configuration)。

</LegacySection>

<LegacySection id="弹幕统计">

此节内容已移至 [设置参考](../reference/settings.md#弹幕统计)。

</LegacySection>

<LegacySection id="资源限制-resource-limits">

此节内容已移至 [设置参考](../reference/settings.md#资源限制-resource-limits)。

</LegacySection>

<LegacySection id="并发与性能-concurrency-performance">

此节内容已移至 [设置参考](../reference/settings.md#并发与性能-concurrency-performance)。

</LegacySection>

<LegacySection id="网络与系统-network-system">

此节内容已移至 [设置参考](../reference/settings.md#网络与系统-network-system)。

</LegacySection>

<LegacySection id="保留策略-retention">

此节内容已移至 [设置参考](../reference/settings.md#保留策略-retention)。

</LegacySection>

<LegacySection id="流水线配置-pipeline-configuration">

此节内容已移至 [设置参考](../reference/settings.md#流水线配置-pipeline-configuration)。

</LegacySection>

<LegacySection id="环境变量">

此节内容已移至 [环境变量](../reference/environment.md#环境变量)。

</LegacySection>

<LegacySection id="通用">

此节内容已移至 [环境变量](../reference/environment.md#通用)。

</LegacySection>

<LegacySection id="路径">

此节内容已移至 [环境变量](../reference/environment.md#路径)。

</LegacySection>

<LegacySection id="关闭">

此节内容已移至 [环境变量](../reference/environment.md#关闭)。

</LegacySection>

<LegacySection id="网络">

此节内容已移至 [环境变量](../reference/environment.md#网络)。

</LegacySection>

<LegacySection id="安全与认证">

此节内容已移至 [环境变量](../reference/environment.md#安全与认证)。

</LegacySection>

<LegacySection id="登录限流">

此节内容已移至 [环境变量](../reference/environment.md#登录限流)。

</LegacySection>

<LegacySection id="令牌过期">

此节内容已移至 [环境变量](../reference/environment.md#令牌过期)。

</LegacySection>

<LegacySection id="浏览器通知-web-push-vapid">

此节内容已移至 [环境变量](../reference/environment.md#浏览器通知-web-push-vapid)。

</LegacySection>

<LegacySection id="后端服务">

此节内容已移至 [环境变量](../reference/environment.md#后端服务)。

</LegacySection>

<LegacySection id="资源限制-docker">

此节内容已移至 [环境变量](../reference/environment.md#资源限制-docker)。

</LegacySection>

<LegacySection id="文件名模板变量">

此节内容已移至 [文件名模板变量](../reference/filenames.md#文件名模板变量)。

</LegacySection>

<LegacySection id="大括号变量-curly-brace-variables">

此节内容已移至 [文件名模板变量](../reference/filenames.md#大括号变量-curly-brace-variables)。

</LegacySection>

<LegacySection id="百分号占位符-percent-placeholders-ffmpeg-风格">

此节内容已移至 [文件名模板变量](../reference/filenames.md#百分号占位符-percent-placeholders-ffmpeg-风格)。

</LegacySection>

<LegacySection id="流水线目标路径占位符">

此节内容已移至 [文件名模板变量](../reference/filenames.md#流水线目标路径占位符)。

</LegacySection>
