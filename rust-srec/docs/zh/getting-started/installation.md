# 安装

## 选择部署方式

| 方式 | 适用场景 | Web 界面 | API |
|---|---|---|---|
| [Docker](./docker.md) | 大多数用户和生产主机 | `http://localhost:15275` | `http://localhost:12555/api` |
| [桌面应用](#桌面应用) | 在一台个人电脑上录制 | 内置于应用 | 仅供应用内部使用 |
| 预编译二进制 | 仅后端或自定义部署 | 需单独部署前端 | 后端默认：`http://localhost:12555/api` |
| [systemd 服务](#systemd-服务-linux) | 不使用 Docker 运行后端的 Linux 主机 | 需单独部署前端 | `http://localhost:12555/api` |
| 使用示例 `.env` 的源码工作区 | 开发与贡献 | `http://localhost:15275` | `http://localhost:12555/api` |

Docker 会把前端容器的 `80` 端口和后端容器的 `8080` 端口映射到表中的宿主机端口。容器内部端口不是宿主机浏览器应访问的地址。

## Docker（推荐）

Docker 已打包后端、前端和所需运行时依赖。请先按 [Docker 部署指南](./docker.md)安装，再继续[完成第一次录制](./first-recording.md)。

## 桌面应用

桌面应用在 Windows、Linux 或 macOS 的同一个窗口中同时运行后端和 Web 界面。请从包含桌面版构建的发布版的 [GitHub Releases](https://github.com/hua0512/rust-srec/releases) 页面下载安装包。它不需要 `.env` 文件：会自行生成 `JWT_SECRET`，只在本机监听，并在你选择其他**输出文件夹**之前把录制保存到其应用数据目录下的 `output` 文件夹。同一时间只能运行一个实例，且不能与独立后端共用同一个数据库。打开后会自动登录；如果这台电脑还有其他人使用，请在**桌面 → 后端与安全**中开启**需要密码登录**，并按提示设置自己的密码。

## 预编译二进制

从 [GitHub Releases](https://github.com/hua0512/rust-srec/releases) 下载适合操作系统和架构的发布包。

`rust-srec` 可执行文件运行后端。完整的浏览器使用体验还需要单独部署前端，或直接采用 Docker 部署。向其他机器开放后端之前，必须生成至少 32 字符且唯一的 `JWT_SECRET`。

独立后端创建全新数据库时，会使用 `OUTPUT_DIR` 初始化录制文件夹；未设置或为空白时使用 `./output`。相对路径会按启动时的工作目录解析并保存为绝对路径。之后启动时始终保留已保存的设置，即使 `OUTPUT_DIR` 已改变。已有安装请在**设置 → 全局 → 输出文件夹**中修改录制目录。

## systemd 服务（Linux）

仓库提供了 `rust-srec/rust-srec.service`，这是一个已做安全加固的 unit，用于把预编译后端二进制作为系统服务运行。它只托管后端；完整的浏览器使用体验仍需单独部署前端，或改用 Docker 部署。

### 安装

以 root 身份，在存放已下载的 `rust-srec` 二进制和 `rust-srec.service` 的目录中执行：

```bash
useradd --system --home-dir /var/lib/rust-srec --shell /usr/sbin/nologin rust-srec
install -D -m 0755 rust-srec /opt/rust-srec/rust-srec
install -d -m 0750 -o root -g rust-srec /etc/rust-srec
umask 027 && printf 'JWT_SECRET=%s\n' "$(openssl rand -hex 32)" \
  > /etc/rust-srec/rust-srec.env
chown root:rust-srec /etc/rust-srec/rust-srec.env
install -D -m 0644 rust-srec.service /etc/systemd/system/rust-srec.service
```

重装时，如果 `/var/lib/rust-srec` 或 `/var/log/rust-srec` 是上一次安装遗留下来的目录，请在首次启动前修正所有权：

```bash
[ -d /var/lib/rust-srec ] && chown -R rust-srec:rust-srec /var/lib/rust-srec
[ -d /var/log/rust-srec ] && chown -R rust-srec:rust-srec /var/log/rust-srec
```

跳过这一步会把修正所有权的工作留给 systemd 在 unit 启动过程中完成；在庞大的录制目录树上，这可能超过启动超时并导致启动失败。

然后启动服务：

```bash
systemctl daemon-reload && systemctl enable --now rust-srec
```

该账号的家目录必须是 `/var/lib/rust-srec`，且必须可写——rclone、rship、BaiduPCS-Go 和 aliyunpan 都会在其中改写状态和会话文件。unit 同时显式设置了 `ALIYUNPAN_CONFIG_DIR=/var/lib/rust-srec/aliyunpan`，因为 `aliyunpan` 在 `~/.config/aliyunpan` 或 `~/.aliyunpan` 尚未存在时会回退到可执行文件所在目录（不使用 systemd 的裸机运行应自行设置 `ALIYUNPAN_CONFIG_DIR` 或提前创建 `~/.config/aliyunpan`）。`/opt` 下的安装目录不能作为家目录，unit 的加固设置让它保持只读。

`StateDirectory=` 和 `LogsDirectory=` 会在每次启动时创建 `/var/lib/rust-srec`、`/var/lib/rust-srec/output` 和 `/var/log/rust-srec`，全新主机无需预先准备任何目录。

`/etc/rust-srec/rust-srec.env` 通过 `EnvironmentFile=` 加载。服务缺少 `JWT_SECRET` 会拒绝启动，因此该文件实际上是必需的。Web Push（VAPID）密钥，以及 ffmpeg、rclone、rship、streamlink 或 DanmakuFactory 的 `*_PATH` 覆盖项也应写在这里。文件中的每一项都会覆盖 unit 自身的 `Environment=` 设置。

Docker Compose 安装脚本默认将 `RUST_SREC_DIR` 设为 `./rust-srec`，但 [Docker 部署指南](./docker.md#安装脚本) 中也以 `/opt/rust-srec` 作为示例。两种部署共用一台主机且把 Docker 安装到 `/opt/rust-srec` 时，请为二进制选择其他路径。

验证服务：

```bash
systemctl status rust-srec
journalctl -u rust-srec --since "5 min ago"
curl http://localhost:12555/api/health/live
```

### 设置录制目录

全新数据库会使用 `OUTPUT_DIR=/var/lib/rust-srec/output`。已有数据库会保留已保存的 `output_folder`（包括 Docker 旧默认路径 `/app/output`）；请把**设置 → 全局 → 输出文件夹**改为 `/var/lib/rust-srec/output` 或已存在、归属 `rust-srec` 且列在 `ReadWritePaths=` 下的卷，并保持 `RUST_SREC_OUTPUT_ROOTS` 一致，以免写入门控报告降级。录制量超过几百 GB 时，建议在 `ReadWritePaths=` 下使用独立卷，而不是嵌套在 `/var/lib/rust-srec` 内。

### unit 设置的变量

| 变量 | 值 |
|---|---|
| `DATABASE_URL` | `sqlite:///var/lib/rust-srec/rust-srec.db` |
| `LOG_DIR` | `/var/log/rust-srec` |
| `OUTPUT_DIR` | `/var/lib/rust-srec/output` |
| `RUST_SREC_OUTPUT_ROOTS` | `/var/lib/rust-srec/output` |
| `ALIYUNPAN_CONFIG_DIR` | `/var/lib/rust-srec/aliyunpan` |
| `API_BIND_ADDRESS` | `0.0.0.0` |
| `API_PORT` | `12555` |
| `RUST_LOG` | `info` |
| `RUST_SREC_SHUTDOWN_TIMEOUT_SECS` | `30` |
| `RUST_SREC_SHUTDOWN_FORCE_RESERVE_SECS` | `2` |

以上都可以在 `/etc/rust-srec/rust-srec.env` 中覆盖。`TimeoutStopSec=35` 必须始终大于 `RUST_SREC_SHUTDOWN_TIMEOUT_SECS`；只调整其中一个，会导致 systemd 在录制尚未收尾时就发送 `SIGKILL`。

### 文件权限与安全加固 {#文件权限}

`UMask=0027` 让录制文件写为 `-rw-r-----`，只有 `rust-srec` 及其用户组可读。需要读取这些文件的账号（如媒体库扫描器）应加入 `rust-srec` 组，或在 drop-in 中调整 `UMask=`。unit 完整的沙盒加固规则、`ProtectSystem=strict` 说明以及 GPU 转码覆盖方式见[安全](../operations/security.md)。

## 从源码构建

### 环境要求

- [rustup](https://rustup.rs/)。仓库在 `rust-toolchain.toml` 中固定了工具链，首次执行 `cargo` 命令时 rustup 会自动安装并选用它。若使用其他方式安装的 Rust，版本须不低于 1.95，即工作区 `Cargo.toml` 中声明的 `rust-version`。
- Git 和 C/C++ 编译器。不需要 CMake 或 `protoc`。
- 运行前端时需要 Node.js 26，以及 `rust-srec/frontend/package.json` 声明的 pnpm 版本。
- 数 GB 空闲磁盘空间用于依赖和构建产物。

按操作系统安装原生构建工具：

```bash
# Debian 或 Ubuntu
sudo apt-get install git build-essential

# Fedora 或 RHEL
sudo dnf install git gcc gcc-c++

# macOS
xcode-select --install
```

Windows 请安装 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 并勾选 **使用 C++ 的桌面开发** 工作负载，然后以默认的 MSVC 主机安装 Rust。请使用默认 feature 构建；在 Windows 上 `--all-features` 需要额外的 OpenSSL 构建工具。

桌面应用、依赖外部工具的测试及其他贡献者环境配置，请参阅[开发环境](../development/setup.md)。

### 构建并配置后端

```bash
git clone https://github.com/hua0512/rust-srec.git
cd rust-srec
cargo build --locked --release -p rust-srec
```

后端通过 `dotenvy` 加载 `.env`，它只会在**当前工作目录**及上级目录中向上查找，**不会**向下进入 `rust-srec/` 子目录。请把 `.env` 放在计划启动二进制的目录中：

```bash
# 方式 A：把 .env 放在仓库根目录，并从根目录启动
cp rust-srec/.env.example .env

# 方式 B：把 .env 放在 rust-srec/ 目录，并从 rust-srec/ 目录启动
cd rust-srec && cp .env.example .env
```

把 `.env` 中的 `JWT_SECRET` 替换为至少 32 字符的随机值。

主要后端设置：

| 变量 | 用途 | 示例文件值 |
|---|---|---|
| `JWT_SECRET` | 签发访问和刷新令牌；必填 | 必须替换占位值 |
| `DATABASE_URL` | SQLite 数据库位置 | `sqlite:./srec.db` |
| `API_BIND_ADDRESS` | 监听的网络接口 | `0.0.0.0` |
| `API_PORT` | API 端口 | `12555` |
| `OUTPUT_DIR` | 独立后端全新数据库的初始录制文件夹；不覆盖已保存的设置 | `./output` |
| `RUST_LOG` | 日志级别 | `info` |

可用 `openssl rand -hex 32` 生成密钥。PowerShell 命令如下：

```powershell
$bytes = New-Object Byte[] 32
[Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
-join ($bytes | ForEach-Object { "{0:x2}" -f $_ })
```

在存放 `.env` 的目录中启动后端：

```bash
# 若 .env 位于仓库根目录：
./target/release/rust-srec

# 若 .env 位于 rust-srec/ 目录内：
cd rust-srec && ../target/release/rust-srec
```

### 以开发模式运行前端

```bash
cd rust-srec/frontend
cp .env.example .env
pnpm install --frozen-lockfile
pnpm dev
```

请替换前端 `.env` 中的 `SESSION_SECRET`。其中的 API 地址已指向后端 `12555` 端口；Vite 开发界面使用 `15275` 端口。

## 外部工具

内置 Mesio 下载引擎不依赖 Streamlink。只有选择相应功能时才需要安装外部工具：

- 非 Docker 环境使用 FFmpeg 处理器或基于 FFmpeg 的工作流时，安装 `ffmpeg` 并加入 `PATH`（或通过 `FFMPEG_PATH` 指定路径）。
- 选择 Streamlink 下载引擎或提取器时，安装 `streamlink` 并加入 `PATH`。
- 使用 `rclone` 云存储上传处理器时，安装 [rclone](https://rclone.org/) 并加入 `PATH`（或通过 `RCLONE_PATH` 指定路径）。
- 使用 `rship` 多云上传处理器时，安装 [rship](https://hua0512.github.io/rship/) 并加入 `PATH`（或通过 `RSHIP_PATH` 指定路径）。
- 使用 `danmaku_factory` 弹幕 XML 转 ASS 字幕处理器时，安装 [DanmakuFactory](https://github.com/hihkm/DanmakuFactory) 并加入 `PATH`（或通过 `DANMAKU_FACTORY_PATH` 指定路径）。
- 使用 `baidupcs` 百度网盘上传处理器时，安装 [BaiduPCS-Go](https://github.com/qjfoidnh/BaiduPCS-Go) 并加入 `PATH`（或通过 `BAIDUPCS_PATH` 指定路径）。
- 使用 `aliyunpan` 阿里云盘上传处理器时，安装 [aliyunpan](https://github.com/tickstep/aliyunpan) 并加入 `PATH`（或通过 `ALIYUNPAN_PATH` 指定路径）。
- Docker 镜像已经包含其支持的运行时工具，标准 Docker 部署不需要在宿主机重复安装。

## 下一步

打开所选部署方式对应的 Web 地址，并按[完成第一次录制](./first-recording.md)操作。面向公网或长期运行前，请先完成[生产部署](../operations/production.md)检查清单。
