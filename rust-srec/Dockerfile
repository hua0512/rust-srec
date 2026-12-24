# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.95.0
ARG CARGO_PROFILE=release

# =============================================================================
# Stage 0: Chef - Rust toolchain + prebuilt cargo-chef (shared base)
# =============================================================================
FROM lukemathwalker/cargo-chef:latest-rust-${RUST_VERSION}-trixie AS chef
WORKDIR /app
ENV CARGO_INCREMENTAL=0

# =============================================================================
# Stage 1: Planner - Generate recipe.json (dependency manifest)
# =============================================================================
FROM chef AS planner

# Stub unrelated workspace members (CLIs, desktop) before copying real files so
# edits to their sources never invalidate planner or builder.
RUN mkdir -p mesio-cli/src strev-cli/src danmaku-cli/src rust-srec/desktop-host/src \
    && printf 'fn main() {}\n' > mesio-cli/src/main.rs \
    && printf 'fn main() {}\n' > strev-cli/src/main.rs \
    && printf 'fn main() {}\n' > danmaku-cli/src/main.rs \
    && : > rust-srec/desktop-host/src/lib.rs

# Copy manifests and backend sources via `--link` so planner and builder share
# identical content-addressed source blobs. Migrations and runtime scripts are
# omitted here because `cargo chef prepare` does not read them.
COPY --link Cargo.toml Cargo.lock ./
COPY --link mesio-cli/Cargo.toml ./mesio-cli/
COPY --link strev-cli/Cargo.toml ./strev-cli/
COPY --link danmaku-cli/Cargo.toml ./danmaku-cli/
COPY --link rust-srec/desktop-host/Cargo.toml ./rust-srec/desktop-host/
COPY --link crates ./crates
COPY --link rust-srec/Cargo.toml ./rust-srec/
COPY --link rust-srec/crates ./rust-srec/crates
COPY --link rust-srec/src ./rust-srec/src

# Limit the recipe to the backend binary.
# This avoids pulling in unrelated workspace members (e.g. the desktop host crate).
RUN cargo chef prepare --recipe-path recipe.json --bin rust-srec

# =============================================================================
# Stage 2: Cacher - Build dependencies only (highly cacheable)
# =============================================================================
FROM chef AS cacher

ARG TARGETARCH

# Install build dependencies once so both cacher and builder reuse this layer
# across dev and release profiles.
RUN --mount=type=cache,id=apt-cache-cacher-trixie-${TARGETARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=apt-lists-cacher-trixie-${TARGETARCH},target=/var/lib/apt/lists,sharing=locked \
    set -eux; \
    rm -f /etc/apt/apt.conf.d/docker-clean; \
    echo 'Binary::apt::APT::Keep-Downloaded-Packages "true";' > /etc/apt/apt.conf.d/keep-cache; \
    apt-get update; \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        pkg-config \
        libssl-dev

COPY --link --from=planner /app/recipe.json recipe.json

ARG CARGO_PROFILE

# Build only dependencies - this layer is cached if recipe.json unchanged.
# The recipe has a reduced workspace and lockfile; keep any lockfile updates
# confined to this dependency cache rather than the final application build.
RUN cargo chef cook --profile "${CARGO_PROFILE}" --recipe-path recipe.json \
    --package rust-srec --bin rust-srec --features tls-native-fallback

# =============================================================================
# Stage 3: Builder - Build the actual application binaries
# =============================================================================
# Inherit directly from cacher so /app/target and /usr/local/cargo stay in place
# without duplicating multi-GB layers into the BuildKit registry cache.
FROM cacher AS builder

# Replace cargo-chef's skeleton sources and reduced lockfile with stubs for
# unrelated workspace members; real backend sources follow via `--link`.
RUN rm -rf Cargo.toml Cargo.lock recipe.json rust-srec crates mesio-cli strev-cli danmaku-cli \
    && mkdir -p mesio-cli/src strev-cli/src danmaku-cli/src rust-srec/desktop-host/src \
    && printf 'fn main() {}\n' > mesio-cli/src/main.rs \
    && printf 'fn main() {}\n' > strev-cli/src/main.rs \
    && printf 'fn main() {}\n' > danmaku-cli/src/main.rs \
    && : > rust-srec/desktop-host/src/lib.rs

# Copy workspace files ordered least-to-most frequently changed.
# `rust-srec/scripts/` is intentionally omitted so hook edits never rebuild Rust.
COPY --link Cargo.toml Cargo.lock ./
COPY --link mesio-cli/Cargo.toml ./mesio-cli/
COPY --link strev-cli/Cargo.toml ./strev-cli/
COPY --link danmaku-cli/Cargo.toml ./danmaku-cli/
COPY --link rust-srec/desktop-host/Cargo.toml ./rust-srec/desktop-host/
COPY --link crates ./crates
COPY --link rust-srec/Cargo.toml ./rust-srec/
COPY --link rust-srec/migrations ./rust-srec/migrations
COPY --link rust-srec/crates ./rust-srec/crates
COPY --link rust-srec/src ./rust-srec/src

ARG CARGO_PROFILE

# Build both release binaries in one pass so the `vapid` target reuses this stage
# instead of compiling the workspace dependency graph a second time.
# Enable native-tls fallback for legacy TLS endpoints (e.g. Douyu CDN/danmu).
# Remove `target/` after staging `/out` so `mode=max` registry caches only upload
# the final binaries for this stage while `cacher`'s dependency `target/` stays
# intact in the parent layer.
RUN cargo build --locked --profile "${CARGO_PROFILE}" --features tls-native-fallback -p rust-srec --bin rust-srec --bin rust-srec-vapid \
    && mkdir -p /out \
    && cp "target/${CARGO_PROFILE}/rust-srec" "target/${CARGO_PROFILE}/rust-srec-vapid" /out/ \
    && rm -rf target

# =============================================================================
# Optional target: tiny rust-srec-vapid image (`--target vapid`)
# =============================================================================
FROM debian:trixie-slim AS vapid

WORKDIR /app

COPY --link --from=builder /out/rust-srec-vapid /app/rust-srec-vapid

ENTRYPOINT ["./rust-srec-vapid"]

# =============================================================================
# Runtime tool fetchers (built in parallel, isolated from runtime apt-get)
# =============================================================================
FROM debian:trixie-slim AS tools-base

ARG TARGETARCH

RUN --mount=type=cache,id=apt-cache-tools-trixie-${TARGETARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=apt-lists-tools-trixie-${TARGETARCH},target=/var/lib/apt/lists,sharing=locked \
    set -eux; \
    rm -f /etc/apt/apt.conf.d/docker-clean; \
    echo 'Binary::apt::APT::Keep-Downloaded-Packages "true";' > /etc/apt/apt.conf.d/keep-cache; \
    apt-get update; \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        unzip \
        xz-utils

FROM tools-base AS fetch-ffmpeg
RUN set -eux; \
    arch="$(uname -m)"; \
    case "$arch" in \
        x86_64)  url="https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linux64-gpl.tar.xz" ;; \
        aarch64) url="https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linuxarm64-gpl.tar.xz" ;; \
        *) echo "Unsupported architecture: $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/ffmpeg.tar.xz "$url"; \
    mkdir -p /out /tmp/ffmpeg; \
    tar -xJf /tmp/ffmpeg.tar.xz -C /tmp/ffmpeg --strip-components=1; \
    install -m 0755 /tmp/ffmpeg/bin/ffmpeg /tmp/ffmpeg/bin/ffprobe /tmp/ffmpeg/bin/ffplay /out/; \
    rm -rf /tmp/ffmpeg /tmp/ffmpeg.tar.xz

FROM tools-base AS fetch-rclone
RUN set -eux; \
    curl -fsSL -o /tmp/rclone-install.sh https://rclone.org/install.sh; \
    bash /tmp/rclone-install.sh; \
    rm -f /tmp/rclone-install.sh; \
    bin="$(command -v rclone)"; \
    install -Dm0755 "$bin" /out/rclone; \
    rm -f "$bin"

FROM tools-base AS fetch-rship
ARG RSHIP_VERSION=0.1.4
RUN set -eux; \
    curl -fsSL -o /tmp/rship-install.sh https://hua0512.github.io/rship/install.sh; \
    sh /tmp/rship-install.sh --version "v${RSHIP_VERSION}"; \
    rm -f /tmp/rship-install.sh; \
    bin="$(PATH="/usr/local/bin:/usr/bin:/root/.local/bin:$PATH" command -v rship)"; \
    install -Dm0755 "$bin" /out/rship; \
    rm -f "$bin"

# DEPRECATED: Built-in danmaku XML-to-ASS conversion is enabled by default.
# External DanmakuFactory bundling is kept temporarily for compatibility with
# explicit `binary_path` / `DANMAKU_FACTORY_PATH` overrides and will be removed
# in a future release.
FROM tools-base AS fetch-danmaku
ARG DANMAKU_FACTORY_VERSION=2.0.0
RUN set -eux; \
    arch="$(dpkg --print-architecture)"; \
    case "$arch" in \
        amd64) danmaku_arch="x86_64" ;; \
        arm64) danmaku_arch="arm64" ;; \
        *) echo "Unsupported architecture: $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/danmaku.zip "https://github.com/renmu123/DanmakuFactory/releases/download/v${DANMAKU_FACTORY_VERSION}/DanmakuFactory-linux-${danmaku_arch}-CLI.zip"; \
    unzip /tmp/danmaku.zip -d /tmp/danmaku; \
    install -Dm0755 /tmp/danmaku/DanmakuFactory /out/DanmakuFactory; \
    rm -rf /tmp/danmaku.zip /tmp/danmaku

FROM tools-base AS fetch-baidupcs
ARG BAIDUPCS_GO_VERSION=4.0.1
RUN set -eux; \
    arch="$(dpkg --print-architecture)"; \
    curl -fsSL -o /tmp/baidupcs.zip "https://github.com/qjfoidnh/BaiduPCS-Go/releases/download/v${BAIDUPCS_GO_VERSION}/BaiduPCS-Go-v${BAIDUPCS_GO_VERSION}-linux-${arch}.zip"; \
    unzip /tmp/baidupcs.zip -d /tmp/baidupcs; \
    install -Dm0755 /tmp/baidupcs/*/BaiduPCS-Go /out/BaiduPCS-Go; \
    rm -rf /tmp/baidupcs.zip /tmp/baidupcs

FROM tools-base AS fetch-aliyunpan
ARG ALIYUNPAN_VERSION=0.4.0
RUN set -eux; \
    arch="$(dpkg --print-architecture)"; \
    curl -fsSL -o /tmp/aliyunpan.zip "https://github.com/tickstep/aliyunpan/releases/download/v${ALIYUNPAN_VERSION}/aliyunpan-v${ALIYUNPAN_VERSION}-linux-${arch}.zip"; \
    unzip /tmp/aliyunpan.zip -d /tmp/aliyunpan; \
    install -Dm0755 "$(find /tmp/aliyunpan -type f -name aliyunpan | head -n 1)" /out/aliyunpan; \
    rm -rf /tmp/aliyunpan.zip /tmp/aliyunpan

FROM tools-base AS fetch-streamlink-plugin
RUN set -eux; \
    mkdir -p /out; \
    curl -fsSL -o /out/twitch.py \
        'https://github.com/2bc4/streamlink-ttvlol/releases/latest/download/twitch.py'

# =============================================================================
# Runtime stage (last stage remains the default build target)
# =============================================================================
FROM debian:trixie-slim AS runtime

ARG TARGETARCH

# Install runtime dependencies and userspace GPU drivers for VA-API / QSV / Vulkan.
# FFmpeg (yt-dlp/FFmpeg-Builds) dynamically loads libva.so.2, libva-drm.so.2,
# libvulkan.so.1, and the Intel oneVPL GPU runtime (libmfx-gen.so.1.2) via dlopen
# when present.
RUN --mount=type=cache,id=apt-cache-runtime-trixie-${TARGETARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=apt-lists-runtime-trixie-${TARGETARCH},target=/var/lib/apt/lists,sharing=locked \
    set -eux; \
    rm -f /etc/apt/apt.conf.d/docker-clean; \
    echo 'Binary::apt::APT::Keep-Downloaded-Packages "true";' > /etc/apt/apt.conf.d/keep-cache; \
    if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
        sed -i 's/^Components: main$/Components: main contrib non-free non-free-firmware/' /etc/apt/sources.list.d/debian.sources; \
    elif [ -f /etc/apt/sources.list ]; then \
        sed -i 's/ main$/ main contrib non-free non-free-firmware/' /etc/apt/sources.list; \
    fi; \
    apt-get update; \
    GPU_PACKAGES="libva2 libva-drm2 mesa-va-drivers libvulkan1 mesa-vulkan-drivers"; \
    if [ "$(dpkg --print-architecture)" = "amd64" ]; then \
        GPU_PACKAGES="$GPU_PACKAGES intel-media-va-driver-non-free i965-va-driver-shaders libmfx-gen1.2"; \
    fi; \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        fontconfig \
        fonts-wqy-microhei \
        libssl3t64 \
        locales \
        python3 \
        python3-pip \
        unzip \
        xz-utils \
        $GPU_PACKAGES; \
    sed -i '/en_US.UTF-8/s/^# //g' /etc/locale.gen; \
    locale-gen

# Install Streamlink using a BuildKit cache mount so pip wheels are reused locally
# without baking `/root/.cache/pip` into the runtime image.
RUN --mount=type=cache,id=pip-cache-trixie-${TARGETARCH},target=/root/.cache/pip,sharing=locked \
    pip3 install --break-system-packages streamlink

# Copy independently fetched external tools via `--link` so each layer stays
# parent-independent across apt-get and individual tool updates.
COPY --link --from=fetch-ffmpeg /out/ /usr/local/bin/
COPY --link --from=fetch-rclone /out/rclone /usr/local/bin/rclone
COPY --link --from=fetch-rship /out/rship /usr/local/bin/rship
# DEPRECATED: Kept temporarily for compatibility with explicit external
# DanmakuFactory overrides (`binary_path` / `DANMAKU_FACTORY_PATH`); built-in
# conversion is enabled by default and this binary will be removed in a future release.
COPY --link --from=fetch-danmaku /out/DanmakuFactory /usr/local/bin/DanmakuFactory
COPY --link --from=fetch-baidupcs /out/BaiduPCS-Go /usr/local/bin/BaiduPCS-Go
COPY --link --from=fetch-aliyunpan /out/aliyunpan /usr/local/bin/aliyunpan
COPY --link --from=fetch-streamlink-plugin /out/twitch.py /root/.local/share/streamlink/plugins/twitch.py

WORKDIR /app

# Watchtower pre-update hook: gates container auto-updates on /api/health/idle.
# Copied before the application binary since it changes far less often.
COPY --link --chmod=755 rust-srec/scripts/watchtower-pre-update.sh /app/watchtower-pre-update.sh

# Copy the built binary last so code-only changes invalidate a single small layer.
COPY --link --from=builder /out/rust-srec /app/rust-srec

# Set UTF-8 locale, NVIDIA Container Toolkit capabilities (no-op when no NVIDIA
# GPU is present), and external uploader config/state paths inside the mounted
# `/app/config` volume. Placed after RUN/COPY so env changes never bust layers.
ENV LANG=en_US.UTF-8 \
    LANGUAGE=en_US:en \
    LC_ALL=en_US.UTF-8 \
    NVIDIA_VISIBLE_DEVICES=all \
    NVIDIA_DRIVER_CAPABILITIES=compute,video,utility \
    BAIDUPCS_GO_CONFIG_DIR=/app/config/BaiduPCS-Go \
    ALIYUNPAN_CONFIG_DIR=/app/config/aliyunpan \
    RSHIP_CONFIG=/app/config/rship/config.toml \
    RSHIP_STATE_DIR=/app/config/rship/state

# Expose the default port (adjust as needed)
EXPOSE 8080

# Run the application
CMD ["./rust-srec"]
