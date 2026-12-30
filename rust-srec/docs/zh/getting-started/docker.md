# Docker 部署

标准 Docker 部署会在同一台宿主机上运行后端和前端容器，并通过绑定挂载持久化数据。

## 前置要求

- [Docker Engine 或 Docker Desktop](https://docs.docker.com/get-docker/)
- [Docker Compose v2](https://docs.docker.com/compose/install/)（命令行格式为 `docker compose`）
- 容量充足的持久化存储空间，用于存放录制文件

## 安装脚本

Linux 与 macOS：

```bash
curl -fsSL https://docs.srec.rs/install.sh | SREC_LANG=zh bash
```

Windows PowerShell：

```powershell
$env:SREC_LANG = "zh"; irm https://docs.srec.rs/install.ps1 | iex
```

安装脚本会自动下载 Compose 与环境变量示例文件、生成唯一密钥、检测可选的 NVIDIA GPU 支持，并询问是否立即启动服务。未设置 `VERSION` 时，脚本会询问你要安装稳定版 `latest` 镜像还是开发版 `dev` 镜像。Linux/macOS 和 Windows 两个入口都会根据 `SREC_LANG` 或系统语言自动选择对应语言的脚本；上面的命令显式指定了 `zh`，因此即使系统语言不是中文，也会运行中文安装脚本。

<Callout type="warning" title="审查远程脚本">

通过管道将远程脚本直接交给 Shell 运行，会直接执行网络上实时返回的内容。有变更审核要求的环境，建议先将脚本下载到本地，检查其内容与校验值后再执行，或者采用下方的手动安装方式。

</Callout>

安装参数：

| 变量 | 用途 | 默认值 |
|---|---|---|
| `SREC_LANG` | `en` 或 `zh` | 按系统语言检测 |
| `RUST_SREC_DIR` | 安装目录 | `./rust-srec` |
| `VERSION` | 镜像标签 | `latest` |

如果需要使用经过验证的固定版本，请显式指定版本标签。Linux/macOS 示例：

```bash
curl -fsSL https://docs.srec.rs/install.sh | SREC_LANG=zh RUST_SREC_DIR=/opt/rust-srec VERSION=v0.9.3 bash
```

<Callout type="warning" title="与 systemd 服务的路径冲突">

[systemd 服务](./installation.md#systemd-服务-linux) 会将后端二进制文件安装到 `/opt/rust-srec/rust-srec`。如果两种部署方式共用一台主机，请为 `RUST_SREC_DIR` 指定其他路径。

</Callout>

## 手动安装

1. 创建目录并下载两个文件：

   - <DownloadLink href="/docker-compose.example.yml">docker-compose.example.yml</DownloadLink>
   - <DownloadLink href="/env.zh.example">.env.example</DownloadLink>

2. 分别重命名为 `docker-compose.yml` 和 `.env`。
3. 生成两个互不相同的随机密钥，分别填入 `.env` 中的 `JWT_SECRET` 和 `SESSION_SECRET`。如果留空，Compose 会主动拒绝启动。
4. 检查并按需调整目录路径、时区、端口和 `VERSION`。
5. 启动并验证：

```bash
docker compose up -d
docker compose ps
curl http://localhost:12555/api/health/live
```

可以使用 `openssl rand -hex 32` 生成密钥；如果没有安装 openssl，也可以用 `python3 -c 'import secrets; print(secrets.token_hex(32))'`。Windows PowerShell 可执行：

```powershell
$bytes = New-Object Byte[] 32
[Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
-join ($bytes | ForEach-Object { "{0:x2}" -f $_ })
```

## 默认布局

| 宿主机 | 容器 | 用途 |
|---|---|---|
| `./data` | `/app/data` | SQLite 数据库与应用数据 |
| `./config` | `/app/config` | 平台配置 |
| `./output` | `/app/output` | 录制文件与后处理输出 |
| `./logs` | `/app/logs` | 应用日志 |
| `12555` | 后端 `8080` | API 与 Swagger |
| `15275` | 前端 `80` | Web 界面 |

长期运行建议改用宿主机的绝对路径。示例 Compose 文件已预设 `unless-stopped` 重启策略、后端健康检查、前端启动依赖顺序以及容器日志轮转。

## 访问与首次登录

- Web 界面：`http://localhost:15275`
- Swagger UI：`http://localhost:12555/api/docs`
- 初始账号：`admin` / `admin123!`

首次登录时系统会要求修改默认密码，完成后即可继续 [完成第一次录制](./first-recording.md)。

## 可选配置

### 代理

让平台流量经过代理有两种方式：

- **已保存的代理**：在 **设置 → 代理** 中添加代理，然后在 **设置 → 全局 → 网络与系统** 中将其设为 **默认代理**，或只为需要的平台、模板、主播或账号单独指定。这种方式无需改动 `.env`，通知推送和文件上传仍按原网络直连，且不同平台与账号可以各自使用不同代理。
- **系统代理**：在 `.env` 中配置 `HTTP_PROXY`、`HTTPS_PROXY` 和 `NO_PROXY`（示例 Compose 文件已将这些变量传入后端），其中 `NO_PROXY` 应包含 `localhost,127.0.0.1,rust-srec`。修改后需重建后端容器使其生效，再在需要的位置选择 **系统代理**。注意，无论应用内的代理如何设置，这些环境变量都会同时作用于通知推送和上传工具。

选择 **直连** 时会忽略上述系统代理环境变量，FFmpeg 与 Streamlink 同样如此。详见 [代理](../concepts/configuration.md#proxies)。

### 浏览器推送

生成 VAPID 密钥并填入 `.env`，然后重启后端容器。除 `localhost` 外，使用 Web 推送（Web Push）必须启用 HTTPS。详见 [通知系统](../concepts/notifications.md#web-push)。

### NVIDIA GPU

安装宿主机驱动和 [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html)，下载 <DownloadLink href="/docker-compose.gpu.yml">docker-compose.gpu.yml</DownloadLink>，然后执行：

```bash
docker compose -f docker-compose.yml -f docker-compose.gpu.yml up -d
docker exec rust-srec nvidia-smi
```

该覆盖文件会为容器请求 `gpu`、`compute`、`video` 和 `utility` 四项能力。其中 `utility` 用于提供 `nvidia-smi`，**系统健康** 页面依赖它来检测并展示 GPU 状态；若自行编写覆盖文件，请务必保留全部四项。在 Docker 29.1 及更高版本中，也可以改用工具包生成的设备规范（CDI），此时容器实际获得的设备能力由该规范决定，上述列表将被忽略。

让容器能够访问 GPU 只是启用硬件加速的前提；你还需要在后处理工作流中选择支持 NVENC 的操作预设，并可在 **系统健康** 中查看 GPU 组件状态。

### Intel 与 AMD 显卡（VA-API / QSV / Vulkan） {#intel-and-amd-gpus}

后端 Docker 镜像基于 Debian 13（Trixie）构建，内置的 FFmpeg 已编入 VA-API、Intel QSV（仅限 `amd64`）和 Vulkan Video 支持，并预装了对应的用户态驱动（`mesa-va-drivers`、`mesa-vulkan-drivers`，以及 `amd64` 上的 `intel-media-va-driver-non-free`、`i965-va-driver-shaders` 和 `libmfx-gen1.2`）。下载 <DownloadLink href="/docker-compose.dri.yml">docker-compose.dri.yml</DownloadLink> 将 `/dev/dri` 传入容器后执行：

```bash
docker compose -f docker-compose.yml -f docker-compose.dri.yml up -d
docker exec rust-srec ls -l /dev/dri
```

随后在 **转换** 或 **弹幕压制** 步骤的 **硬件加速** 中选择 VA-API、QSV 或 Vulkan 编码器（或直接使用内置的 **VA-API** / **QSV** 预设）——界面会自动探测宿主机/容器内实际可用的硬件加速方式与编码器并标出 **可用** 徽标。Intel QSV 使用 oneVPL GPU 运行时（`libmfx-gen1.2`，支持 11 代 Tiger Lake 及更新的酷睿、Core Ultra 与 Arc 显卡）；较老的 6–10 代 Intel 核显请改用 **VA-API**。宿主机有多张显卡时，可在 **硬件设备** 中填写渲染节点（如 `/dev/dri/renderD129`）或 Vulkan 设备索引。**系统健康** 会同时监测 NVIDIA 显卡与 Linux `/dev/dri/renderD*` 渲染节点，在设备不可访问或权限丢失时发出 **GPU 不可用** 通知。

## 清理存储

清理空间时，请只删除挂载输出目录内部的文件；容器运行期间切勿重命名、替换或移动作为绑定挂载源的宿主机目录本身。部分文件管理器在删除目录时会将其移入回收站，同样可能导致运行中的容器继续指向一个已孤立的旧目录。

如果 **系统健康** 中的输出根目录状态显示为 `not_found`，请在核对宿主机目录后重启容器，以重建挂载命名空间；因该故障而停止的主播随后会自动恢复检测。如果显示为 `storage_full`，只需直接释放空间（切勿替换目录本身），输出目录写入保护会在后续探测时自动恢复。详见 [存储与容量](../operations/storage.md) 和 [常见问题](./faq.md#清理磁盘后录制仍未恢复)。

## 停止、更新与移除

```bash
# 停止并保留数据
docker compose stop

# 再次启动
docker compose up -d
```

升级并修改 `VERSION` 前，请先阅读 [升级与回滚](../operations/upgrading.md)。执行 `docker compose down` 会移除容器和网络，但不会删除绑定挂载的宿主机数据；手动删除任何宿主机目录前，请务必核对完整路径。

如果计划将服务开放到公网，请务必按 [生产部署](../operations/production.md) 与 [安全](../operations/security.md) 配置反向代理、TLS、安全 Cookie 与网络访问限制，切勿直接将示例端口暴露在公网上。

<LegacySection id="gpu-硬件加速-nvidia">

此节内容已移至 [NVIDIA GPU](#nvidia-gpu)。

</LegacySection>
