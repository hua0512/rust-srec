# 环境变量 {#环境变量}

你可以在 <DownloadLink href="/env.zh.example" filename=".env.example">.env</DownloadLink> 文件中配置以下环境变量。

大多数数值类变量的值无效时（例如 `API_PORT=80800`），服务器会在启动时报错并停止，错误信息会注明具体变量名；未设置或留空时使用默认值。以下两组变量例外：

- `API_LOGIN_MAX_FAILURES`、`API_LOGIN_IP_MAX_FAILURES` 和 `API_LOGIN_WINDOW_SECS` 在值无效时记录警告并回退到默认值。
- `LOG_MAX_FILE_BYTES`、`LOG_MAX_FILES`、`RUST_SREC_SHUTDOWN_TIMEOUT_SECS` 和 `RUST_SREC_SHUTDOWN_FORCE_RESERVE_SECS` 在值无效或显式设为空值（`VAR=`）时都会导致启动失败；需取消设置才能使用默认值。

## 通用 {#通用}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `TZ` | 容器时区 | `UTC`（建议 `Asia/Shanghai`） |
| `VERSION` | Docker 镜像版本标签 | `latest` |
| `WATCHTOWER_POLL_INTERVAL` | 可选的 Docker Compose `watchtower` 自动更新服务的轮询间隔（秒） | `3600` |

## 路径 {#路径}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `DATA_DIR` | 应用数据目录 | `./data` |
| `CONFIG_DIR` | Docker Compose 挂载到容器内 `/app/config` 的宿主机目录，用于存放外部工具配置（如 rclone、rship、BaiduPCS-Go）；平台配置保存在 SQLite 中 | `./config` |
| `OUTPUT_DIR` | 仅在独立后端创建全新数据库时用于初始化 `global_config.output_folder`；启动写入探测和磁盘空间健康检查读取已保存的 `global_config.output_folder` 及各层覆盖项。在 Docker Compose 中它是宿主机绑定挂载目录，容器内使用 `OUTPUT_DIR=/app/output`。已有数据库设置会保留。 | `./output` |
| `LOG_DIR` | 日志文件目录。相对路径按进程工作目录解析；随附的系统服务单元会显式设为 `/var/log/rust-srec`，以免日志文件落进状态目录。参见[安装](../getting-started/installation.md)。 | `./logs` |
| `LOG_MAX_FILE_BYTES` | 启动时读取的单个托管日志分段字节上限，整数范围 1024 至 1073741824；超大记录会被截断并附加标记。 | `16777216`（16 MiB） |
| `LOG_MAX_FILES` | 启动时读取的托管日志分段数量上限，含当前文件，整数范围 2 至 1024。共享 `LOG_DIR` 的实例应保持设置一致；参见[保留上限](../operations/monitoring.md#日志)。 | `16` |

<Callout type="tip" title="初始录制目录与已保存的录制目录">

独立后端使用 `OUTPUT_DIR` 初始化全新数据库的 `output_folder`，未设置或为空白时使用 `./output`。相对路径按启动工作目录解析并保存为绝对路径。Docker Compose 和 systemd 服务单元分别提供 `/app/output` 和 `/var/lib/rust-srec/output`。

如果初始迁移或输出文件夹保存失败，下次启动会沿用首次尝试时选定的绝对路径继续初始化，即使 `OUTPUT_DIR` 或工作目录已改变。

之后的启动会保留已保存的设置。如需更改，请编辑 **设置 → 全局 → 输出文件夹**，也可按平台、模板和主播分别覆盖。应以应用显示的解析后路径为准。已有二进制或系统服务安装若仍使用 `/app/output`，需要将该设置改为可写目录。

配置显式输出根目录边界时，请确保 `RUST_SREC_OUTPUT_ROOTS` 与已保存的输出文件夹保持一致。启动探测只读取已保存的输出设置及各层覆盖项；初始化完成后，旧的 `OUTPUT_DIR` 值不会额外引入新的探测位置。

</Callout>

## 关闭 {#关闭}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `RUST_SREC_SHUTDOWN_TIMEOUT_SECS` | 独立后端进程的严格关闭期限（秒） | `30` |
| `RUST_SREC_SHUTDOWN_FORCE_RESERVE_SECS` | 在期限内为强制终止进程树预留的时间（秒）；必须大于零且小于总期限 | `2` |
| `RUST_SREC_CONTAINER_STOP_GRACE_PERIOD` | Docker Compose 发送外部 SIGKILL 前的等待时间；必须长于后端关闭期限 | `35s` |
| `RUST_SREC_RUNTIME_MARKER_PATH` | 强制终止或崩溃后保留的异常退出恢复标记文件路径 | 位于 SQLite 数据库旁边 |

独立后端默认允许 30 秒关闭，最后两秒预留给强制进程清理。通过 `RUST_SREC_SHUTDOWN_TIMEOUT_SECS` 调整总时限，强制清理预留时间需大于零且小于总时限。Docker 的停止宽限期必须长于后端关闭期限。

强制退出或崩溃会在数据库旁保留恢复标记，后续正常退出不会清除此前尚未解决的恢复状态。只有在后端已停止且核对完中断文件后，才能删除该标记。退出状态码 `124` 表示硬期限耗尽，`125` 表示无法请求终止进程树。信号和进程清理细节见[运行时关闭](../development/architecture.md#可观测性、健康检查与优雅退出)。

## 网络 {#网络}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `API_BIND_ADDRESS` | 后端 API 绑定的 IP 地址 | `0.0.0.0` |
| `API_PORT` | 后端 API 的外部端口 | `12555` |
| `FRONTEND_PORT` | Web 界面的外部端口 | `15275` |
| `BACKEND_URL` | 前端访问后端的内部 URL | `http://rust-srec:8080` |
| `HTTP_PROXY` | 普通 HTTP 请求使用的代理，仅在代理设置为 **系统代理** 时生效 | - |
| `HTTPS_PROXY` | HTTPS 请求使用的代理，仅在代理设置为 **系统代理** 时生效 | - |
| `ALL_PROXY` | 未设置更具体的变量时，两者共用的代理 | - |
| `NO_PROXY` | 绕过代理的主机列表（逗号分隔） | - |

这些代理变量（大小写均可）仅在全局、平台、模板、主播、账号、通知渠道或上传步骤的[代理设置](../concepts/configuration.md#choosing-a-proxy)为 **系统代理** 时生效。**直连** 会忽略它们（桌面应用的[检查更新](../concepts/configuration.md#choosing-a-proxy)除外），此时 FFmpeg 和 Streamlink 启动时也不会带上这些变量。服务器在启动时读取它们，修改后请重启。rclone、rship、BaiduPCS-Go 和 aliyunpan 启动时同样不带这些变量，已保存的代理则以 `HTTP_PROXY` 和 `HTTPS_PROXY`（对 rship 同时设置 `RSHIP_PROXY`）传给它们。邮件通知从不使用代理。全新安装，或从全局代理处于关闭状态的旧版本升级时，若启动时设置了 `HTTP_PROXY`、`HTTPS_PROXY` 或 `ALL_PROXY`，全局默认代理会设为 **系统代理**；详见[升级代理设置](../operations/upgrading.md#proxy-settings)。

## 安全与认证 {#安全与认证}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `JWT_SECRET` | JWT 签名密钥（**必需**，除非使用下述仅限本地的关闭选项） | - |
| `AUTH_DISABLED` | 仅在绑定到回环地址的本地开发环境中关闭后端认证 | `false` |
| `API_CORS_ORIGINS` | 关闭认证时，允许跨域调用 API 的浏览器来源列表（逗号分隔的精确 `scheme://host[:port]`） | 本地开发服务器与桌面应用的来源 |
| `API_LOGIN_MAX_FAILURES` | 单个账号在窗口内允许的登录失败次数 | `5` |
| `API_LOGIN_IP_MAX_FAILURES` | 单个来源地址在窗口内允许的登录失败次数 | `100` |
| `API_LOGIN_WINDOW_SECS` | 登录失败统计窗口长度（秒） | `900`（15 分钟） |
| `JWT_ISSUER` | JWT 签发者标识 | `rust-srec` |
| `JWT_AUDIENCE` | JWT 受众标识 | `rust-srec-api` |
| `SESSION_SECRET` | 前端会话加密密钥（**必需**，至少 32 个字符） | - |
| `COOKIE_SECURE` | 设为 `true` 以强制仅通过 HTTPS 发送 Cookie | （自动） |
| `CSRF_TRUSTED_ORIGINS` | 除自身地址外，网页界面还接受其操作请求的来源，逗号分隔的精确来源（`scheme://host[:port]`）。在前端容器上设置 | - |
| `MIN_PASSWORD_LENGTH` | 用户密码最小长度 | `8` |

后端在未配置非空 `JWT_SECRET` 时会拒绝启动。仅在本地开发时，可以同时设置 `AUTH_DISABLED=true` 和 `API_BIND_ADDRESS=127.0.0.1`（或 `::1`）来关闭认证。通配地址、主机名和非回环绑定地址均不能使用此关闭选项。

关闭认证时，只有 `API_CORS_ORIGINS` 中列出的来源可以从浏览器跨域调用 API；默认列表包含 `http://localhost:15275`、`http://127.0.0.1:15275`、`http://[::1]:15275` 和 `app://rust-srec`（桌面版）。设置该变量可覆盖默认值——每一项必须是不带路径的精确来源，格式错误的条目会在启动时记录警告并被忽略。来自其他来源的请求会被拒绝并返回 `403`；`Host` 请求头既不是回环名称也不是所配置绑定地址的请求同样会被拒绝。启用认证时该变量不生效，任何来源都可以发起请求，因为受保护路由仍然需要 Bearer 令牌。

网页界面会拒绝来自其他页面的操作请求，并返回 `Request refused: it did not come from this site`。会发送 `Sec-Fetch-Site` 的浏览器（通过 HTTPS 或在 `localhost` 上访问的新版浏览器）只按该请求头判断。否则（例如通过纯 HTTP 访问局域网地址，或使用旧版浏览器），网页界面会将页面地址与浏览器打开的地址比较：主机和端口取自 `Host` 请求头，反向代理改写 `Host` 时取自 `X-Forwarded-Host`；若发送了 `X-Forwarded-Proto`，还会比较协议。转发的主机必须包含浏览器所用的端口（nginx 中应使用 `$http_host`，而不是 `$host`）。此时如果代理改写了 `Host` 却没有发送 `X-Forwarded-Host`，所有操作都会因此失败；请让代理转发带端口的原始 `Host`（或设置 `X-Forwarded-Host`），或将打开网页界面所用的地址加入 `CSRF_TRUSTED_ORIGINS`，例如 `https://srec.example.com`。代理也不能去掉 `Referer` 请求头。格式错误的条目会在启动时记录警告并被忽略。前端容器对每个“来源 + 主机”组合只记录一次拒绝日志，最多记录前 100 个组合。

## 登录限流 {#登录限流}

`POST /api/auth/login` 会在滑动窗口内统计失败次数，配额用尽后返回 `429` 并在 `Retry-After` 中给出等待时间。每次尝试同时受两个配额约束：

- **按账号**（`API_LOGIN_MAX_FAILURES`，默认 5）。登录成功会立即清零。
- **按来源地址**（`API_LOGIN_IP_MAX_FAILURES`，默认 100）。这个配额刻意放得很宽：来源地址取自 TCP 连接的对端，且不信任 `X-Forwarded-For`，因此在本项目自带的前端容器、nginx 或任何反向代理之后，**所有登录都来自代理的地址**。请把它理解为对密码哈希开销的上限，而不是针对某个用户的锁定——在配额用尽期间，该代理之后的所有用户都会被限流。如果这一点比哈希开销上限更重要，可以调大；只有在浏览器直连后端时才建议调低。

两者共用 `API_LOGIN_WINDOW_SECS` 设置的窗口长度。

## 令牌过期 {#令牌过期}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `ACCESS_TOKEN_EXPIRATION_SECS` | JWT 访问令牌有效期（秒） | `3600`（1 小时） |
| `REFRESH_TOKEN_EXPIRATION_SECS` | JWT 刷新令牌有效期（秒） | `604800`（7 天） |
| `REFRESH_TOKEN_REUSE_GRACE_SECS` | 刷新令牌被使用后的这段秒数内，没有收到响应的客户端可以再次提交它来换取新令牌；`0` 表示不允许。见[刷新令牌轮换](../operations/security.md#刷新令牌轮换) | `60` |
| `REVOKE_ALL_ON_REFRESH_TOKEN_REUSE` | 超过上述时间后重放已使用的刷新令牌时，撤销该用户的全部会话，而不只是该令牌所属的会话（`true`/`false`，也接受 `1`/`0`、`yes`/`no`、`on`/`off`；其他值视为 `true`） | `false` |

## 浏览器通知 {#浏览器通知-web-push-vapid}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `WEB_PUSH_VAPID_PUBLIC_KEY` | VAPID 公钥（base64url 格式，无填充）。留空或不设置时禁用。 | - |
| `WEB_PUSH_VAPID_PRIVATE_KEY` | VAPID 私钥（base64url 格式，无填充）。留空或不设置时禁用。 | - |
| `WEB_PUSH_VAPID_SUBJECT` | VAPID subject（例如 `mailto:admin@localhost`） | `mailto:admin@localhost` |

## 后端服务 {#后端服务}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `RUST_LOG` | 日志过滤指令（`trace`、`debug`、`info`、`warn`、`error` 或按模块指定的过滤规则）。Docker Compose 默认设为 `info`；独立二进制默认值为 `rust_srec=info,sqlx=warn,mesio_engine=info,flv=info,hls=info`。 | `rust_srec=info,sqlx=warn,mesio_engine=info,flv=info,hls=info`（独立二进制）/ `info`（Docker） |
| `DATABASE_URL` | SQL 数据库连接字符串。表中所列是 Docker `.env` 设置的值。未设置时后端回退到 `sqlite:srec.db?mode=rwc`，相对工作目录解析；随附的系统服务单元则设为 `sqlite:///var/lib/rust-srec/rust-srec.db`。运行时恢复标记文件由该 URL 推导，保存在数据库文件同级目录下。 | `sqlite:///app/data/rust-srec.db`（Docker） |
| `RUST_SREC_LOCALE` | 后端通知字符串的语言环境。影响所有通知事件——直播上/下线、录制生命周期、分段、后处理任务、系统告警、凭据事件。支持：`en`、`zh-CN`。 | `en` |
| `RUST_SREC_PUBLIC_URL` | 可选的 rust-srec Web 界面公网基础地址（例如 `https://srec.example.com`）。当 **设置 → 全局 → 公网 Web 地址** 留空时作为回退值，用于为 Telegram 直达按钮、Discord 嵌入卡片、Gotify 点击跳转与邮件通知生成会话、任务与设置页直达链接。 | - |
| `MIMALLOC_ALLOW_THP` | 仅限 Linux。后端自身的内存是否可以使用透明大页（THP）。未设置该变量时，后端会为自己关闭透明大页，因为在 `transparent_hugepage` 为 `always` 的主机上，透明大页会让后端占用远超实际需要的内存。后端启动的 FFmpeg、rclone 等工具仍沿用系统设置。设为 `1` 可让后端重新使用透明大页。 | `0` |
| `RUST_SREC_OUTPUT_ROOTS` | 以逗号分隔的 **绝对** 路径列表，用于指定输出目录写入保护的输出根目录边界。未设置时，写入保护默认取每个解析后输出路径的前 **两级目录** 作为分组边界（例如 `/rec/huya/X/20260415` 归入 `/rec/huya`，`/home/user/recordings/X/20260415` 归入 `/home/user`）。取前两级目录是兼顾安全的最小默认值——可避免在 `/home/...` 布局下把不同用户目录误归入同一个输出根目录。如果你采用 `/rec` 这类单挂载点布局，希望整个挂载点共用同一个输出根目录（从而在写入故障时只收到一条聚合通知，而不是按平台分别通知），请显式设置：`RUST_SREC_OUTPUT_ROOTS=/rec`。 | - |

默认规则会把较深层的路径归入更宽泛的上级分组：例如 `/var/lib/rust-srec/output` 会归入 `/var/lib`。启动探测实际测试的是映射到该分组的具体录制目录，因此不要求上级只读目录具有写权限。设置 `RUST_SREC_OUTPUT_ROOTS=/var/lib/rust-srec/output` 可为该目录单独划定边界；配置多个显式前缀时，按最长匹配优先。显式边界本身也会被探测，因此应指向可写的录制位置。发现范围的限制详见[输出根探测](../operations/storage.md#输出根探测)。

## 外部工具 {#外部工具}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `PLAYBACK_FFMPEG_PATH` | 为无法播放 HEVC 的浏览器将视频转换为 H.264 时使用的 FFmpeg 程序，不影响其他用途。直播流和 FLV 录播需要 FFmpeg 6.1 或更高版本，部分 FLV 录播需要 8.0。 | `FFMPEG_PATH`，其次 `ffmpeg` |
| `FFMPEG_PATH` | 后处理使用的 FFmpeg 程序；Streamlink 引擎配置未指定 FFmpeg 路径时，以及 FFmpeg 下载引擎配置未指定程序路径时，也使用它。 | `ffmpeg` |
| `FFPROBE_PATH` | `audio_extract` 和 `merge` 使用的 FFprobe 程序，也用于在删除源文件前[检查新文件](processors.md#source-check)；同时在 `danmaku_factory` 探测非 FLV、MP4/MOV/fMP4、MPEG-TS 容器时作为回退使用 | `ffprobe` |
| `STREAMLINK_PATH` | 使用 Streamlink 获取直播流，以及添加主播时检查 Streamlink 能否处理该地址所用的 Streamlink 程序，平台设置中的 `streamlink.binary_path` 指定了其他程序时除外。Streamlink 下载引擎使用其自身配置中的程序路径。 | `streamlink` |
| `RCLONE_PATH` | `rclone` 处理器使用的 rclone 程序 | `rclone` |
| `RSHIP_PATH` | 预设未设置 `binary_path` 时使用的 rship 程序 | `rship` |
| `RSHIP_CONFIG` | rship 的 `config.toml` 配置文件路径（预设未设置 `config_path` 时使用） | rship 默认路径（Docker 中为 `/app/config/rship/config.toml`） |
| `RSHIP_STATE_DIR` | rship 保存 SQLite WAL 断点续传检查点与 OAuth 令牌的状态目录（预设未设置 `state_dir` 时使用） | rship 默认路径（Docker 中为 `/app/config/rship/state`） |
| `BAIDUPCS_PATH` | 预设未设置 `binary_path` 时使用的 BaiduPCS-Go 程序 | `BaiduPCS-Go` |
| `BAIDUPCS_GO_CONFIG_DIR` | BaiduPCS-Go 保存登录会话与 `pcs_config.json` 的配置目录（预设未设置 `config_dir` 时使用） | BaiduPCS-Go 默认路径（Docker 中为 `/app/config/BaiduPCS-Go`） |
| `ALIYUNPAN_PATH` | 预设未设置 `binary_path` 时使用的 `aliyunpan` 程序 | `aliyunpan` |
| `ALIYUNPAN_CONFIG_DIR` | `aliyunpan` 保存 OAuth 登录会话与 `aliyunpan_config.json` 的配置目录（预设未设置 `config_dir` 时使用） | `aliyunpan` 默认路径（Docker 中为 `/app/config/aliyunpan`） |
| `DANMAKU_FACTORY_PATH` | **已弃用**：可选的外部 DanmakuFactory 程序路径（步骤未设置 `binary_path` 时使用）。**弹幕转字幕** 默认使用内置转换，无需外部程序；外部 DanmakuFactory CLI 支持将在后续版本移除，建议取消设置该变量。 | 内置转换 |

只写程序名时在 `PATH` 中查找。Docker 镜像已内置这些工具。

## Docker 资源限制 {#资源限制-docker}
| 变量 | 说明 | 默认值 |
|------|------|--------|
| `CPU_LIMIT` | 容器可使用的最大 CPU 核心数 | `4` |
| `MEMORY_LIMIT` | 容器可使用的最大内存 | `4G` |
| `CPU_RESERVATION` | 容器保留的 CPU 核心数 | `1` |
| `MEMORY_RESERVATION` | 容器保留的内存 | `512M` |
