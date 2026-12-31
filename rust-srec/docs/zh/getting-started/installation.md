# 安装

## 选择部署方式

| 方式 | 适用场景 | Web 界面 | API |
|---|---|---|---|
| [Docker](./docker.md) | 大多数用户和生产主机 | `http://localhost:15275` | `http://localhost:12555/api` |
| [桌面应用](#桌面应用) | 在个人电脑上本地录制 | 内置于应用 | 仅供应用内部使用 |
| 预编译二进制 | 仅部署后端或自定义部署 | 需单独部署前端 | 后端默认：`http://localhost:12555/api` |
| [systemd 服务](#systemd-服务-linux) | 不使用 Docker 的 Linux 主机 | 需单独部署前端 | `http://localhost:12555/api` |
| 源码工作区（使用示例 `.env`） | 开发与贡献 | `http://localhost:15275` | `http://localhost:12555/api` |

Docker 会把前端容器的 `80` 端口和后端容器的 `8080` 端口映射到表中的宿主机端口。不要在宿主机浏览器里直接访问容器内部端口。

## Docker（推荐）

Docker 打包了后端、前端及所需的运行时依赖。请先按 [Docker 部署指南](./docker.md) 完成部署，再继续 [完成第一次录制](./first-recording.md)。

<span id="desktop-app" className="block scroll-mt-24" aria-hidden="true" />

## 桌面应用

桌面应用将录制端和 Web 界面整合在一起，可在 Windows、macOS 或 Linux 上运行。请从 [GitHub Releases](https://github.com/hua0512/rust-srec/releases) 下载适合你系统的文件：

| 系统 | 文件 | 说明 |
|---|---|---|
| Windows 10 或更高版本 | `…-setup.exe` | 只为当前用户安装 |
| | `….msi` | 为这台电脑的所有用户安装 |
| | `rust-srec-desktop-portable-….zip` | 免安装，可在任意文件夹中运行 |
| macOS 13 或更高版本 | `rust-srec-desktop-aarch64-….dmg` | 适用于 Apple 芯片 |
| | `rust-srec-desktop-x86_64-….dmg` | 适用于 Intel 处理器 |
| Debian 12、Ubuntu 22.04 或更高版本 | `….deb` | 使用 `sudo apt install ./<文件>` 安装 |
| Fedora、openSUSE | `….rpm` | 使用 `sudo dnf install ./<文件>` 或 `sudo zypper install ./<文件>` 安装 |
| 其他 Linux 发行版 | `….AppImage` | 添加可执行权限后即可运行。如果有适合的安装包，请优先使用：Ubuntu 24.04 等发行版不允许 AppImage 使用浏览器引擎的沙箱 |

Linux 用户请根据处理器选择 `x86_64` 或 `aarch64`（ARM）文件。

首次启动时，应用会请你添加第一位主播，并显示录制文件的保存位置：默认是系统视频文件夹中的 `Rust-Srec` 文件夹，也可以另选。之后可在 **设置 → 桌面** 中更改。桌面应用无需配置 `.env` 文件：它会自动生成 `JWT_SECRET`，并且只在本机监听。从应用中保存的文件（例如配置备份和日志归档）会存放到系统的 **下载** 文件夹，且不会覆盖其中已有的文件。

- **关闭窗口：** 应用会留在托盘（macOS 上是菜单栏）中继续录制。它会询问一次你是否希望这样，之后可通过 **关闭窗口时** 更改。退出应用时，会先等待正在进行的录制保存完成。
- **托盘中的内存占用：** 窗口收进托盘 5 分钟后，应用会卸载窗口以释放内存；如果有视频正在播放或有内容尚未保存，则会保留窗口。录制不受影响，重新打开时会回到你离开的页面。如需关闭此功能，请在 **设置 → 桌面** 中关闭 **在托盘中节省内存**（macOS 上为 **在菜单栏中节省内存**）。
- **密码：** 应用会自动登录。如果这台电脑还有其他人使用，请在 **设置 → 桌面** 中开启 **要求输入密码**，并按提示设置自己的密码。
- **FFmpeg：** Linux 安装包自带一份 FFmpeg，用于播放 HEVC 视频；如果系统中没有安装 FFmpeg，其他功能也会使用它。在 Windows 和 macOS 上，后处理以及播放系统无法解码的 HEVC 视频都需要[自行安装 FFmpeg](#外部工具)。
- **更新：** 直接安装新版本即可覆盖旧版本。Windows 安装程序会先让应用完成录制并退出；在其他系统上，请先自行退出应用。设置和录制文件都会保留。
- **文件被更改：** 在 Windows 和 macOS 上，应用会在加载程序归档的各个部分时进行检查，如果检查未通过就会停止运行，此时窗口可能还没有打开。遇到这种情况时，请重新安装应用，设置和录制文件都会保留。这项检查只涵盖程序归档，且不适用于 Linux。它也不能证明安装包的来源，因为安装包没有发布者签名。请只从 GitHub Releases 下载。
- **只能运行一个：** 同一时间只能运行一个桌面应用，且不能与独立后端共用同一个数据库。如果只想用它查看和控制另一台 rust-srec 服务器，请在 **设置 → 桌面** 中选择 **使用服务器**。

## 预编译二进制

从 [GitHub Releases](https://github.com/hua0512/rust-srec/releases) 下载对应操作系统和架构的发布包，各版本页面均列出了支持的 Linux、Windows 与 macOS 架构。

`rust-srec` 可执行文件只运行后端。如需完整的浏览器管理体验，还需单独部署前端，或改用 Docker 部署。将后端开放给其他机器访问之前，必须生成一个至少 32 位且唯一的 `JWT_SECRET`。

独立后端在创建全新数据库时，会使用 `OUTPUT_DIR` 作为初始录制目录；若未设置或留空，则默认为 `./output`。相对路径会基于启动时的工作目录解析，并以绝对路径保存。此后每次启动都会沿用已保存的设置，即使后来修改了 `OUTPUT_DIR` 也不会覆盖。如需修改已有安装的录制目录，请前往 **设置 → 全局 → 输出文件夹**。

## 验证下载的文件 {#check-a-download}

已签名的版本会在 [GitHub Releases](https://github.com/hua0512/rust-srec/releases) 中多提供两个文件：校验和列表 `SHA256SUMS` 及其签名 `SHA256SUMS.sig`。**缺少其中任何一个，就说明该版本没有签名；到目前为止，还没有任何版本签过名。** 对于没有签名的版本，你只能相信 GitHub 上的文件是正确的。

验证已签名的版本需要 OpenSSH 中的 `ssh-keygen`，大多数系统已自带：

1. 将下载的文件、`SHA256SUMS` 和 `SHA256SUMS.sig` 放在同一个文件夹中。
2. 从 `https://docs.srec.rs/release-signers` 获取项目的公钥，保存到同一个文件夹。不要使用版本页面中附带的公钥。只要这个地址还没有公钥，就说明所有版本都没有签名，也就无法验证。
3. 验证签名，并将 `rust-srec-vX.Y.Z` 换成你要下载的版本标签。在 PowerShell 中，请将命令放进 `cmd /c '…'`。

   ```bash
   ssh-keygen -Y verify -f release-signers -I rust-srec-release -n rust-srec-vX.Y.Z -s SHA256SUMS.sig < SHA256SUMS
   ```

   只有显示 `Good "rust-srec-vX.Y.Z" signature for rust-srec-release` 时，才能继续下一步。
4. 计算你要打开的那个文件的校验和：
   - **Linux：** `sha256sum <文件>`
   - **macOS：** `shasum -a 256 <文件>`
   - **Windows：** 在 PowerShell 中运行 `Get-FileHash <文件>`
5. 在 `SHA256SUMS` 中找到以该文件完整名称结尾的那一行，其中的校验和必须与计算结果完全一致（共 64 个字符，不区分大小写）。如果没有哪一行的文件名与它完全相同，即使其他文件都在列表中，该文件也不属于已签名的版本。

如果某一步未通过，请不要打开该文件。请从 GitHub Releases 重新下载；如果仍未通过，请[提交 Issue](https://github.com/hua0512/rust-srec/issues)。对于没有发布者签名的应用，Windows 和 macOS 仍会显示警告，验证文件不会消除这些警告。

<span id="systemd-service-linux" className="block scroll-mt-24" aria-hidden="true" />

## systemd 服务（Linux） {#systemd-服务-linux}

仓库中提供了 `rust-srec/rust-srec.service`，这是一个经过安全加固的 systemd 服务单元，可将预编译后端二进制作为系统服务运行。它只负责托管后端；如需完整的浏览器使用体验，仍需单独部署前端，或改用 Docker 部署。

### 安装

以 root 身份切换到存放已下载的 `rust-srec` 二进制与 `rust-srec.service` 的目录，执行以下命令：

```bash
useradd --system --home-dir /var/lib/rust-srec --shell /usr/sbin/nologin rust-srec
install -D -m 0755 rust-srec /opt/rust-srec/rust-srec
install -d -m 0750 -o root -g rust-srec /etc/rust-srec
umask 027 && printf 'JWT_SECRET=%s\n' "$(openssl rand -hex 32)" \
  > /etc/rust-srec/rust-srec.env
chown root:rust-srec /etc/rust-srec/rust-srec.env
install -D -m 0644 rust-srec.service /etc/systemd/system/rust-srec.service
```

如果是重新安装，且 `/var/lib/rust-srec` 或 `/var/log/rust-srec` 中保留着之前安装遗留的数据，请在首次启动前先修正目录所有权：

```bash
[ -d /var/lib/rust-srec ] && chown -R rust-srec:rust-srec /var/lib/rust-srec
[ -d /var/log/rust-srec ] && chown -R rust-srec:rust-srec /var/log/rust-srec
```

如果跳过这一步，systemd 会在服务启动时自行递归修正所有权；若录制目录中文件数量庞大，这一过程可能超过启动时限，导致服务启动失败。

然后启动服务：

```bash
systemctl daemon-reload && systemctl enable --now rust-srec
```

该账号的家目录必须设为 `/var/lib/rust-srec` 且保持可写——rclone、rship、BaiduPCS-Go 和 aliyunpan 都会在其中读写状态与会话文件。服务单元同时显式设置了 `ALIYUNPAN_CONFIG_DIR=/var/lib/rust-srec/aliyunpan`，因为当 `~/.config/aliyunpan` 或 `~/.aliyunpan` 尚未存在时，`aliyunpan` 会回退到可执行文件所在目录（不使用 systemd 的裸机部署应自行设置 `ALIYUNPAN_CONFIG_DIR` 或提前创建 `~/.config/aliyunpan`）。不能将 `/opt` 下的安装目录用作家目录，因为服务单元的安全加固规则会使该目录保持只读。

`StateDirectory=` 和 `LogsDirectory=` 会在每次启动时自动创建 `/var/lib/rust-srec`、`/var/lib/rust-srec/output` 和 `/var/log/rust-srec`，全新主机无需提前手动建目录。

`/etc/rust-srec/rust-srec.env` 通过 `EnvironmentFile=` 加载。缺少 `JWT_SECRET` 时服务会拒绝启动，因此该文件在实际部署中是必需的。Web 推送（VAPID）密钥，以及外部工具（如 ffmpeg、rclone、rship、streamlink、BaiduPCS-Go 或 aliyunpan）的 `*_PATH` 路径覆盖项也都应写在这个文件中。文件里的每一项配置都会覆盖服务单元自身的 `Environment=` 默认值。

Docker Compose 安装脚本默认将 `RUST_SREC_DIR` 设为 `./rust-srec`，但 [Docker 部署指南](./docker.md#安装脚本) 中也以 `/opt/rust-srec` 作为示例。如果两种部署方式共用一台主机，且 Docker 安装在了 `/opt/rust-srec`，请为这里的二进制文件另选安装路径。

验证服务：

```bash
systemctl status rust-srec
journalctl -u rust-srec --since "5 min ago"
curl http://localhost:12555/api/health/live
```

### 设置录制目录

全新数据库会使用 `OUTPUT_DIR=/var/lib/rust-srec/output`。已有数据库则会沿用此前保存的 `output_folder`（包括 Docker 旧版默认路径 `/app/output`）；请将 **设置 → 全局 → 输出文件夹** 改为 `/var/lib/rust-srec/output`，或者改为一个已存在、归属 `rust-srec` 且已列入 `ReadWritePaths=` 的独立卷，并保持 `RUST_SREC_OUTPUT_ROOTS` 与之一致，以免输出目录写入保护上报异常降级。当录制文件总量超过几百 GB 时，建议在 `ReadWritePaths=` 下挂载独立存储卷，而不是直接存放在 `/var/lib/rust-srec` 目录内。

### 服务单元设置的变量 {#unit-设置的变量}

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

以上变量均可在 `/etc/rust-srec/rust-srec.env` 中覆盖。请确保服务单元中的 `TimeoutStopSec=35` 始终大于 `RUST_SREC_SHUTDOWN_TIMEOUT_SECS`；如果调大了 `RUST_SREC_SHUTDOWN_TIMEOUT_SECS` 却未在 drop-in 中同步调大 `TimeoutStopSec`，systemd 可能会在录制尚未收尾时就发送 `SIGKILL` 强制终止进程。

### 文件权限与安全加固 {#文件权限}

`UMask=0027` 会将录制文件权限设为 `-rw-r-----`，仅允许 `rust-srec` 用户及其所属用户组读取。需要访问录制文件的其他账号（例如媒体库扫描程序）应加入 `rust-srec` 组，或在 systemd drop-in 覆盖文件中调整 `UMask=`。关于该服务单元完整的沙盒加固规则、`ProtectSystem=strict` 说明以及 GPU 转码覆盖配置，请参阅 [安全](../operations/security.md)。

## 从源码构建

### 环境要求

- [rustup](https://rustup.rs/)。仓库在 `rust-toolchain.toml` 中固定了工具链版本，首次运行 `cargo` 命令时，rustup 会自动安装并切换至该版本。若通过其他方式安装 Rust，版本须不低于 1.95（即工作区 `Cargo.toml` 中声明的 `rust-version`）。
- Git 和 C/C++ 编译器。不需要 CMake 或 `protoc`。
- 运行前端时需要 Node.js 26，以及 `rust-srec/frontend/package.json` 声明的 pnpm 版本。
- 数 GB 空闲磁盘空间，用于存放依赖与构建产物。

按操作系统安装原生构建工具：

```bash
# Debian 或 Ubuntu
sudo apt-get install git build-essential

# Fedora 或 RHEL
sudo dnf install git gcc gcc-c++

# macOS
xcode-select --install
```

Windows 用户请安装 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 并勾选 **使用 C++ 的桌面开发** 工作负载，再以默认的 MSVC 工具链安装 Rust。构建时请使用默认 feature；在 Windows 上启用 `--all-features` 需要额外配置 OpenSSL 构建工具。

关于桌面应用构建、依赖外部工具的测试及其他贡献者环境说明，请参阅 [开发环境](../development/setup.md)。

### 构建并配置后端

```bash
git clone https://github.com/hua0512/rust-srec.git
cd rust-srec
cargo build --locked --release -p rust-srec
```

后端通过 `dotenvy` 加载 `.env`，它只会从 **当前工作目录** 向上逐级查找，**不会** 向下进入 `rust-srec/` 子目录。请把 `.env` 放在你计划启动二进制文件的目录中：

```bash
# 方式 A：把 .env 放在仓库根目录，并从根目录启动
cp rust-srec/.env.example .env

# 方式 B：把 .env 放在 rust-srec/ 目录，并从 rust-srec/ 目录启动
cd rust-srec && cp .env.example .env
```

将 `.env` 中的 `JWT_SECRET` 替换为至少 32 个字符的随机字符串。

主要后端设置：

| 变量 | 用途 | 示例文件值 |
|---|---|---|
| `JWT_SECRET` | 签发访问令牌与刷新令牌；必填 | 必须替换占位值 |
| `DATABASE_URL` | SQLite 数据库位置 | `sqlite:./srec.db` |
| `API_BIND_ADDRESS` | 监听的网络接口 | `0.0.0.0` |
| `API_PORT` | API 端口 | `12555` |
| `OUTPUT_DIR` | 独立后端创建全新数据库时的初始录制目录；不会覆盖已保存的设置 | `./output` |
| `RUST_LOG` | 日志级别 | `info` |

可使用 `openssl rand -hex 32` 生成密钥，Windows 下也可以用 PowerShell 生成：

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

请替换前端 `.env` 中的 `SESSION_SECRET`。示例文件中的 API 地址已默认指向后端的 `12555` 端口；Vite 开发服务器监听 `15275` 端口。

## 外部工具

内置的 Mesio 下载引擎不依赖 Streamlink，**弹幕转字幕**（`danmaku_factory`）也已内置弹幕 XML 转 ASS 字幕能力，无需额外安装外部 DanmakuFactory 程序（外部 DanmakuFactory CLI 覆盖选项已弃用）。只有用到对应功能时，才需要安装以下外部工具：

- 非 Docker 环境下使用 FFmpeg 操作或基于 FFmpeg 的工作流时，请安装 `ffmpeg` 并加入 `PATH`（或通过 `FFMPEG_PATH` 指定路径）。
- 选择 Streamlink 下载引擎或直播地址获取方式时，请安装 `streamlink` 并加入 `PATH`。
- 使用 `rclone` 云存储上传操作时，请安装 [rclone](https://rclone.org/) 并加入 `PATH`（或通过 `RCLONE_PATH` 指定路径）。
- 使用 `rship` 多云上传操作时，请安装 [rship](https://hua0512.github.io/rship/) 并加入 `PATH`（或通过 `RSHIP_PATH` 指定路径）。
- 使用 `baidupcs` 百度网盘上传操作时，请安装 [BaiduPCS-Go](https://github.com/qjfoidnh/BaiduPCS-Go) 并加入 `PATH`（或通过 `BAIDUPCS_PATH` 指定路径）。
- 使用 `aliyunpan` 阿里云盘上传操作时，请安装 [aliyunpan](https://github.com/tickstep/aliyunpan) 并加入 `PATH`（或通过 `ALIYUNPAN_PATH` 指定路径）。
- Docker 镜像已内置上述受支持的运行时工具，标准 Docker 部署无需在宿主机重复安装。

## 下一步

打开对应部署方式的 Web 界面地址，按照 [完成第一次录制](./first-recording.md) 开始使用。若计划将服务开放到公网或长期运行，请先完成 [生产部署](../operations/production.md) 检查清单。
