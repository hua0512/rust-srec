# 系统概览 {#系统架构}

Rust-Srec 持续监控你配置的频道，在开播时自动录制视频与弹幕，并运行后处理工作流。Web 界面与 API 控制的是同一个后端服务。

<AnimatedFlowDemo compact />

```mermaid
flowchart LR
    UI[Web 界面或 API] --> B[后端]
    P[直播平台] --> B
    B --> DB[(SQLite：配置与历史)]
    B --> FILES[录制与弹幕文件]
    FILES --> W[后处理工作流]
    B --> N[通知]
```

## 录制生命周期

1. 后端根据主播的生效配置与时间安排检查直播状态。
2. 当满足录制条件且有空闲并发名额时，下载引擎开始写入视频文件；如果开启了弹幕采集，还会同步写入对应的弹幕文件。
3. 文件大小或时长上限会将录制自动切分为多个分段。**每个分段** 阶段的后处理会逐一处理完成的文件，**分段 + 弹幕** 阶段则会等待同一分段的视频与弹幕全部就绪后再运行。
4. 整场直播会话结束、且前序处理全部完成后，运行 **直播结束** 阶段的步骤。
5. 通知系统会推送你订阅的事件，同时界面中会保留本次会话与产物记录。

## 部署与存储

标准部署包含一个后端服务和一个 SQLite 数据库。Docker 会分别运行后端与前端，桌面应用则在本机运行录制服务。录制产生的文件存放在文件系统中，数据库则保存配置、会话、任务和文件记录。

备份时需要同时保存数据库和录制文件。导出配置不能替代录像备份，删除数据库记录也不一定会删除磁盘上的文件。详见[备份与恢复](../operations/backup-restore.md)和[删除行为](../operations/data-governance.md#删除语义)。

## 配置与日常操作

- [配置层级](./configuration.md)：全局默认值、模板与层级覆盖。
- [录制引擎](./engines.md)：引擎兼容性与功能选项。
- [工作流](./pipeline.md)：后处理触发时机与文件流转规则。
- [监控](../operations/monitoring.md)：健康状态、日志与恢复操作。

关于服务边界、事件投递、数据库事务及 Rust 接口，请参阅[运行时架构](../development/architecture.md)。

<LegacySection id="高层拓扑">

此节内容已移至[运行时架构](../development/architecture.md#高层拓扑)。

</LegacySection>

<LegacySection id="运行时根-servicecontainer">

此节内容已移至[运行时架构](../development/architecture.md#运行时根-servicecontainer)。

</LegacySection>

<LegacySection id="服务容器职责">

此节内容已移至[运行时架构](../development/architecture.md#服务容器职责)。

</LegacySection>

<LegacySection id="核心组件-按实际实现">

此节内容已移至[运行时架构](../development/architecture.md#核心组件-按实际实现)。

</LegacySection>

<LegacySection id="runtimecoordinator-录制启动与取消">

此节内容已移至[运行时架构](../development/architecture.md#录制启动与取消)。

</LegacySection>

<LegacySection id="configservice-配置合并-热更新">

此节内容已移至[运行时架构](../development/architecture.md#configservice-配置合并-热更新)。

</LegacySection>

<LegacySection id="streamermanager-已提交的元数据快照">

此节内容已移至[运行时架构](../development/architecture.md#streamermanager-已提交的元数据快照)。

</LegacySection>

<LegacySection id="scheduler-actor-模型编排-调度">

此节内容已移至[运行时架构](../development/architecture.md#录制控制面)。

</LegacySection>

<LegacySection id="streammonitor-探测-过滤-outbox">

此节内容已移至[运行时架构](../development/architecture.md#探测与持久化存储)。

</LegacySection>

<LegacySection id="sessionlifecycle-会话状态的唯一所有者">

此节内容已移至[运行时架构](../development/architecture.md#streamerfsm-状态机)。

</LegacySection>

<LegacySection id="downloadmanager-下载调度-引擎抽象">

此节内容已移至[运行时架构](../development/architecture.md#downloadmanager-下载调度-引擎抽象)。

</LegacySection>

<LegacySection id="danmuservice-弹幕-聊天采集">

此节内容已移至[运行时架构](../development/architecture.md#danmuservice-弹幕-聊天采集)。

</LegacySection>

<LegacySection id="pipelinemanager-队列-dag-workerpool">

此节内容已移至[运行时架构](../development/architecture.md#pipelinemanager-队列-dag-workerpool)。

</LegacySection>

<LegacySection id="notificationservice-事件分发">

此节内容已移至[运行时架构](../development/architecture.md#notificationservice-事件分发)。

</LegacySection>

<LegacySection id="仓库行写入">

此节内容已移至[运行时架构](../development/architecture.md#仓库行写入)。

</LegacySection>

<LegacySection id="下载器-rust-接口">

此节内容已移至[运行时架构](../development/architecture.md#下载器-rust-接口)。

</LegacySection>

<LegacySection id="ffmpeg-录制事件">

此节内容已移至[运行时架构](../development/architecture.md#ffmpeg-录制事件)。

</LegacySection>

<LegacySection id="关键流程">

此节内容已移至[运行时架构](../development/architecture.md#关键流程)。

</LegacySection>

<LegacySection id="录制生命周期-端到端">

此节内容已移至[运行时架构](../development/architecture.md#录制生命周期-端到端)。

</LegacySection>

<LegacySection id="api-请求流-控制面">

此节内容已移至[运行时架构](../development/architecture.md#api-请求流-控制面)。

</LegacySection>

<LegacySection id="调度器状态与退避">

此节内容已移至[运行时架构](../development/architecture.md#调度器状态与退避)。

</LegacySection>

<LegacySection id="可靠的生命周期反馈">

此节内容已移至[运行时架构](../development/architecture.md#可靠的生命周期反馈)。

</LegacySection>

<LegacySection id="事件驱动通信">

此节内容已移至[运行时架构](../development/architecture.md#事件驱动通信)。

</LegacySection>

<LegacySection id="输出根写入门">

此节内容已移至[运行时架构](../development/architecture.md#输出根写入门)。

</LegacySection>

<LegacySection id="服务所有权">

此节内容已移至[运行时架构](../development/architecture.md#服务所有权)。

</LegacySection>

<LegacySection id="可观测性、健康检查与优雅退出">

此节内容已移至[运行时架构](../development/architecture.md#可观测性、健康检查与优雅退出)。

</LegacySection>

<LegacySection id="后端-rust-接口">

此节内容已移至[运行时架构](../development/architecture.md#后端-rust-接口)。

</LegacySection>

<LegacySection id="actor-终止与唤醒策略">

此节内容已移至[运行时架构](../development/architecture.md#actor-终止与唤醒策略)。

</LegacySection>
