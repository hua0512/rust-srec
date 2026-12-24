# Rust-Srec Premium

Rust-Srec Premium 现已发布，面向捐赠支持项目的用户开放。它在完全开源的社区版基础上，提供多平台批量开播检测与端到端加密云端配置备份。

## 包含的功能

Premium 包含社区版的全部能力，并额外提供：

- **多平台批量开播检测**：为更多直播平台提供批量开播检测，降低监控大量频道时的轮询开销（详见各[平台文档](/platforms/)）。
- **端到端加密云备份**：在多台设备间备份与恢复 Rust-Srec 配置；配置在上传前于本地加密，由你自行保管同步口令与一次性恢复码。
- **多设备与离线使用**：同一份许可证可用于你的多台个人设备，激活后支持离线运行。

## 如何获取授权

Premium 面向项目赞助者开放，建议先了解当前赞助说明后再捐赠：

1. **查看当前说明**：加入 QQ 交流群（`566418735`，二维码见 [捐赠页面](/donate)）查看群公告，或发邮件至 [`support@srec.rs`](mailto:support@srec.rs) 了解当前的赞助方式与授权周期；海外用户也可以直接查看 [GitHub Sponsors](https://github.com/sponsors/hua0512) 上的对应档位。
2. **提交核实**：完成赞助后，在 QQ 群联系群主或发邮件至 [`support@srec.rs`](mailto:support@srec.rs)，附上赞助凭证（或 GitHub 用户名）和用于登录的邮箱。
3. **登录下载**：核实开通后，登录 [portal.srec.rs](https://portal.srec.rs) 即可下载 Premium 版本、获取许可证密钥并查看安装与激活说明。

<Callout type="info" title="已经开通授权？">

直接登录 [portal.srec.rs](https://portal.srec.rs) 即可查看许可证密钥、下载安装包或 Docker 镜像、查阅安装说明并管理云备份。

</Callout>

## 开源承诺

Rust-Srec 的自托管核心将继续遵循 **MIT / Apache-2.0** 双重许可永久免费开源。全部 14 个内置平台（及 Streamlink 扩展）的自动录制、实时流修复、弹幕采集与回放统计、可视化 DAG 后处理工作流、多渠道通知、REST API / MCP 服务，以及哔哩哔哩、Twitch 和 Bigo 的批量检测（含 Bigo 开播通知），都会始终保留在社区版中。
