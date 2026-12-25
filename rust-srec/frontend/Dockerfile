# syntax=docker/dockerfile:1

# Build stage
FROM node:26-alpine AS builder

WORKDIR /app

# Install pnpm before copying manifests so dependency bumps do not reinstall pnpm.
# node:26-alpine ships no corepack, so pnpm is installed directly; keep this
# version matching "packageManager" in package.json.
RUN --mount=type=cache,id=npm-cache,target=/root/.npm,sharing=locked \
    npm install -g pnpm@12.30.1

# Copy dependency manifests only so source edits reuse the installed node_modules layer.
COPY --link package.json pnpm-lock.yaml pnpm-workspace.yaml ./

# Keep the pnpm content-addressable store in a BuildKit cache mount so local
# rebuilds reuse cached packages without bloating the builder layer in registry caches.
RUN --mount=type=cache,id=pnpm-store,target=/pnpm/store,sharing=locked \
    pnpm install --frozen-lockfile --store-dir /pnpm/store

# Copy build configuration and source files ordered least-to-most frequently changed.
# `nginx.conf.template` and `entrypoint.sh` are omitted so runtime config edits
# never trigger a frontend bundle rebuild.
COPY --link tsconfig.json vite.config.ts lingui.config.ts theme-cache-id.ts .oxlintignore ./
COPY --link public ./public
COPY --link src ./src

# Optional build identifier embedded into the UI bundle.
# Declared after dependency install and source COPY so per-commit/per-release
# values (`--build-arg VITE_UI_BUILD=...`) only rerun `pnpm run build` and
# allow dev and release builds to share the earlier layers.
ARG VITE_UI_BUILD
ENV VITE_UI_BUILD=$VITE_UI_BUILD

# Build the application
RUN pnpm run build

# Runtime stage
FROM node:26-alpine AS runtime

ARG TARGETARCH

WORKDIR /app

# nginx fronts the container, gettext supplies envsubst for the nginx
# template, tzdata backs the TZ variable, and su-exec lets the entrypoint drop
# the SSR server to an unprivileged account without a supervisor.
RUN --mount=type=cache,id=apk-cache-frontend-${TARGETARCH},target=/var/cache/apk,sharing=locked \
    apk --cache-dir=/var/cache/apk add --update nginx gettext tzdata su-exec

# Copy rarely-changing runtime configuration before the app bundle.
COPY --link nginx.conf.template /etc/nginx/templates/default.conf.template
COPY --link --chmod=755 entrypoint.sh /entrypoint.sh

# Copy built assets last: they change on every UI edit. They stay root-owned
# and world-readable: the SSR server runs as `node` and only ever reads them,
# so it cannot rewrite its own code.
COPY --link --from=builder /app/.output ./.output

# Default env vars (TZ can be overridden at runtime via `-e TZ=...`).
# Declared after RUN/COPY so env tweaks never invalidate filesystem layers.
ENV PORT=3000 \
    HOST=0.0.0.0 \
    NODE_ENV=production \
    TZ=UTC \
    BACKEND_URL=http://rust-srec:8080

# Expose port 80 (Nginx)
EXPOSE 80

# Start the server via entrypoint
CMD ["/entrypoint.sh"]
