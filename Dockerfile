# Prism Agent Dockerfile
# Multi-stage build for smaller production image.
#
# Base: node:26.15.1-trixie-slim (glibc). The runtime (`prism-server`) and the
# terminal UI (`prism`) are Rust binaries; Node stays for the coding agents' CLIs.

# Stage 1: the Rust binaries, one stage each so the two build at the same time.
# Built on the same Debian release as the runner, so they link against the same
# glibc.
#
# Each crate's dependencies are built first, against stub sources, into a layer
# that only a manifest or lockfile change invalidates. The crate's own build then
# touches the stubs' paths, because cargo would otherwise take a source file older
# than the stub build as already compiled, and removes its target directory, so the
# layer holds the binary alone. Each stage has a registry cache of its own, since two
# cargo processes unpacking into one fail on the same crate.
FROM rust:1.100.1-trixie AS rust-base

WORKDIR /build

RUN apt-get update && apt-get install -y --no-install-recommends cmake && rm -rf /var/lib/apt/lists/*

# The runtime. The database migrations are compiled in.
FROM rust-base AS server-builder

COPY backend/Cargo.toml backend/Cargo.lock ./backend/

RUN --mount=type=cache,id=cargo-registry-server,target=/usr/local/cargo/registry \
    cd backend \
 && mkdir src \
 && echo 'fn main() {}' > src/main.rs \
 && touch src/crate_root.rs \
 && cargo build --release --locked --bin prism-server

COPY prisma/sqlite/migrations ./prisma/sqlite/migrations
COPY extensions/wit ./extensions/wit
COPY backend ./backend

RUN --mount=type=cache,id=cargo-registry-server,target=/usr/local/cargo/registry \
    cd backend \
 && touch src/main.rs src/crate_root.rs \
 && cargo build --release --locked --bin prism-server \
 && cp target/release/prism-server /build/prism-server \
 && rm -rf target

# The terminal UI.
FROM rust-base AS tui-builder

COPY cli/Cargo.toml cli/Cargo.lock ./cli/

RUN --mount=type=cache,id=cargo-registry-tui,target=/usr/local/cargo/registry \
    cd cli \
 && mkdir src \
 && echo 'fn main() {}' > src/main.rs \
 && cargo build --release --locked --bin prism

COPY cli ./cli

RUN --mount=type=cache,id=cargo-registry-tui,target=/usr/local/cargo/registry \
    cd cli \
 && touch src/main.rs \
 && cargo build --release --locked --bin prism \
 && cp target/release/prism /build/prism \
 && rm -rf target

# sqlite3_rsync, which copies the agent's database while the runtime keeps writing
# it: the copy is a consistent snapshot, and a repeat copy sends only the pages that
# changed. Debian trixie, the runner's base, does not package it, so it is compiled
# from SQLite's release archives with the options of SQLite's own makefile, plus URI
# filenames, so that the origin side of a remote copy can name the database as
# `file:<path>?mode=ro` and SQLite opens it read-only.
# The hashes are the SHA3-256 values on https://sqlite.org/download.html.
FROM rust-base AS sqlite-rsync-builder

ARG SQLITE_VERSION=3550000
ARG SQLITE_YEAR=2026
ARG SQLITE_SRC_SHA3=1f452f4ec87773effe57e6cb21a437383b90837d4ad68873de3cecca3c193f0f
ARG SQLITE_AMALGAMATION_SHA3=d1ae05ff834bde94ce8d795034d3727ea12fae09711b96703539ba580b824214

RUN curl -fsSLO "https://sqlite.org/${SQLITE_YEAR}/sqlite-src-${SQLITE_VERSION}.zip" \
 && curl -fsSLO "https://sqlite.org/${SQLITE_YEAR}/sqlite-amalgamation-${SQLITE_VERSION}.zip" \
 && [ "$(openssl dgst -sha3-256 -r sqlite-src-${SQLITE_VERSION}.zip | cut -d' ' -f1)" = "${SQLITE_SRC_SHA3}" ] \
 && [ "$(openssl dgst -sha3-256 -r sqlite-amalgamation-${SQLITE_VERSION}.zip | cut -d' ' -f1)" = "${SQLITE_AMALGAMATION_SHA3}" ] \
 && unzip -q -j sqlite-src-${SQLITE_VERSION}.zip "sqlite-src-${SQLITE_VERSION}/tool/sqlite3_rsync.c" \
 && unzip -q -j sqlite-amalgamation-${SQLITE_VERSION}.zip \
      "sqlite-amalgamation-${SQLITE_VERSION}/sqlite3.c" "sqlite-amalgamation-${SQLITE_VERSION}/sqlite3.h" \
 && gcc -O2 -I. -o sqlite3_rsync \
      -DSQLITE_ENABLE_DBPAGE_VTAB -DSQLITE_THREADSAFE=0 \
      -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_OMIT_DEPRECATED -DSQLITE_USE_URI=1 \
      sqlite3_rsync.c sqlite3.c -lm \
 && strip sqlite3_rsync \
 && ./sqlite3_rsync --version

# Stage 2: the web UI.
FROM node:26.15.1-trixie-slim AS builder

WORKDIR /app

# The web workspace's manifest up front so a single root `npm ci` resolves the
# graph against the committed lockfile.
COPY package.json package-lock.json ./
COPY web/package.json ./web/

# Skip husky install in Docker
ENV HUSKY=0

RUN npm ci --ignore-scripts

# Build the web bundle from the workspace.
COPY web ./web
RUN npm run build --workspace=prism-agent-web

# Stage 3: Production
FROM node:26.15.1-trixie-slim AS runner

WORKDIR /app

# Skip husky install in Docker
ENV HUSKY=0

# openssl for the agent's shell tools; wget for the healthcheck probe.
# git/ca-certificates/curl/libatomic1/gcc/libc-dev/make/zstd are baked
# into the upstream Mirantis Agent Platform shell sandbox image — needed by `gh`'s git
# interop, by mise's install + plugin compile path, and by tools that
# pull zstd-compressed archives. ripgrep is also installed via apt
# instead of via mise because mise's aqua backend lacks a linux/arm64
# build for it; Debian's package is single-binary and works everywhere.
# Ships so `shell_exec` from agents has the same toolchain surface as
# the upstream Mirantis Agent Platform shell sandbox.
#
# poppler-utils (pdftoppm/pdftotext/pdfimages), tesseract-ocr, and the
# fonts stack are the document-skills toolchain — the Anthropic pdf/docx/
# xlsx/pptx skills shell out to them. Unlike the operator CLIs below they
# stay on apt (not mise): they're multi-file C/C++ packages with data files
# and font integration, not the single GitHub-release binaries mise's aqua
# backend handles (same reason ripgrep is apt). This intentionally diverges
# from the shell-sandbox parity set. Python + pandoc, which mise CAN
# provide, are added to the `mise use -g` line below instead.
#
# xvfb + pulseaudio are the voice-meeting toolchain (see backend/src/services/meeting/):
# a browser joins the call, Xvfb gives it a display because Meet's WebRTC path is
# unreliable headless, and PulseAudio's null-sinks are the virtual speaker and
# microphone the runtime exchanges audio through. This is the one place we
# knowingly spend image size on a feature rather than a CLI (~400MB) — unlike
# LibreOffice, left out for exactly that reason, there is no way to be in a
# meeting without a browser and an audio server.
#
# Plank is the dock along the bottom of that desktop, and `gsettings` from
# libglib2.0-bin is how the session tells it how to look and not to hide itself.
# The four packages after it are what the Orchis theme installed below needs to
# draw: the GTK2 engines for the older toolkit, and librsvg for the window
# frames and the wallpaper, both SVG. xz-utils unpacks the theme.
#
# Debian's `chromium` rather than Google Chrome. Chrome does now have arm64 Linux
# builds, and the runtime prefers `/usr/bin/google-chrome` when an image happens to
# provide it — but Meet's refusals turned out to be about being an *anonymous*
# automated guest, not about the browser build, so there is nothing to buy with a
# second browser and a third-party apt repo. Sign-in is the fix (see
# services/meeting/browser-stack.ts).
#
# g++ sits next to gcc because node-gyp compiles C++ native modules with it:
# with gcc alone, `npm install` stops at the first one with
# `make: g++: No such file or directory`. It isn't in the shell-sandbox
# parity list above; Dockerfile.exec carries it for the same reason.
RUN apt-get update && apt-get install -y --no-install-recommends \
        openssl wget \
        git ca-certificates curl libatomic1 gcc g++ libc-dev make zstd \
        ripgrep \
        poppler-utils \
        tesseract-ocr \
        fonts-liberation fonts-dejavu-core fontconfig \
        iptables \
        chromium xvfb pulseaudio pulseaudio-utils \
        xfce4 xfce4-terminal plank libglib2.0-bin \
        gnome-themes-extra gtk2-engines-murrine librsvg2-common xz-utils \
        dbus-x11 ffmpeg xdotool wmctrl x11-xserver-utils \
        at-spi2-core python3-pyatspi \
        tini \
        binutils \
        file \
        p7zip-full \
        sqlite3 \
        unzip \
    && rm -rf /var/lib/apt/lists/*

# Record the CA certificates this image ships, one base64 body per line, so start.sh
# can hand Chromium whatever a sandbox supervisor added to the bundle at boot and
# nothing else. Stored in comparison form rather than as a copy of the bundle so the
# boot path is a single pass and needs no temporary file.
#
# By content, not by position: a bundle that update-ca-certificates regenerates is
# reordered and may be larger, and a positional rule would then offer public roots
# as the difference. Those are certificates Chromium already trusts through its own
# root store, and installing them as policy anchors would exempt them from the
# Certificate Transparency, pinning and validity checks it applies there.
#
# Must stay in this layer: `ca-certificates` above is what creates the bundle. Kept
# under /app rather than beside it, which is update-ca-certificates' own directory.
#
# awk reports nothing wrong about an empty bundle, so the record is checked for
# content here: a base image without certificates fails the build rather than
# shipping a record that only makes itself known as a skipped line at boot.
RUN awk '/BEGIN CERTIFICATE/{c=1;b="";next} /END CERTIFICATE/{c=0;print b;next} c{sub(/\r$/,"");b=b $0}' \
      /etc/ssl/certs/ca-certificates.crt > /app/.ca-certificates.base \
 && [ -s /app/.ca-certificates.base ]

# Coding-agent CLIs inherit credentials from the runtime environment.
RUN npm install -g @anthropic-ai/claude-code @openai/codex

# Operator CLIs via mise — parity with the upstream Mirantis Agent Platform shell
# sandbox image.
# Without these, `shell_exec` is mostly useless: agents asking the obvious
# "list pods in cluster X" / "open a PR" / "list S3 buckets" hit
# `command not found`.
#
# Same tool set as upstream, plus the document-skills interpreter, split
# between mise and apt:
#   - mise (below): awscli, kubectl, gh, jq, yq, python, pandoc.
#   - apt (earlier RUN): ripgrep — mise's aqua plugin lacks a linux/arm64
#     ripgrep build, Debian's package works on both arches — plus
#     poppler-utils/tesseract-ocr/fonts (not single-binary, apt-only).
# python + pandoc go through mise (both first-class, both arm64): one
# consistent mechanism, a current pandoc rather than Debian's older one, and a
# python-build-standalone interpreter that is NOT PEP-668 externally-managed.
# Credentials are out of scope for this image — the outer sandbox's
# MITM-injection model rewrites `__nexus_cred:<id>__` placeholders on
# the wire (no creds on disk).
#
# The image's tools live outside HOME, because the persistent volume is mounted
# at /home/node: a Kubernetes volume hides what the image put there, and a Docker
# named volume copies it in once and keeps that copy through every upgrade. So
# mise is /usr/local/bin/mise, the versions are pinned in the system config
# /etc/mise/config.toml, and the tools are installed by root into mise's system
# data dir, /usr/local/share/mise. Its shims come after the agent's own on PATH:
# a tool the agent installs with `mise use -g` goes to its HOME and wins, and every
# other tool is the current image's version. The config holds exact versions
# (`--pin`), since resolving `latest` at run time needs the network.
#
# Nothing is written to /home/node at build time, for the same reason, so the
# build runs as root and its BuildKit cache mounts are under /root.
ARG MISE_VERSION=v2026.11.14
# mise's aqua backend resolves each tool's release through the GitHub API.
# Unauthenticated that's ~60 req/hr/IP — CI runners share IPs and trip a
# 403 "rate limit exceeded" (e.g. resolving yq's release tag). Mitigated two
# complementary ways:
#   1. Authenticate when a token is supplied via the `github_token` build
#      secret (never persisted in a layer). Raises the API limit by orders of
#      magnitude. Optional (required=false) so a token-less local
#      `docker:build` still works — it just falls back to the cache below.
#   2. Cache mise's download/metadata dir across builds with a BuildKit cache
#      mount, so a cold layer-cache rebuild reuses already-resolved versions
#      and downloaded archives instead of re-hitting the API. The install dir
#      (/usr/local/share/mise) stays in the image layer, so the tools still ship.
RUN --mount=type=secret,id=github_token,required=false \
    --mount=type=cache,target=/root/.cache/mise \
    export MISE_INSTALL_PATH=/usr/local/bin/mise MISE_DATA_DIR=/usr/local/share/mise \
      MISE_CACHE_DIR=/root/.cache/mise; \
    # A tool's release attestation comes from the GitHub API, which now and then
    # answers with something that is not a bundle; the install is retried for it.
    GITHUB_TOKEN="$(cat /run/secrets/github_token 2>/dev/null || true)"; \
    export GITHUB_TOKEN MISE_GITHUB_TOKEN="$GITHUB_TOKEN" AQUA_GITHUB_TOKEN="$GITHUB_TOKEN"; \
    # Never compile Python from source: when a CPython patch release has no
    # python-build-standalone build, mise's compile fallback breaks the image
    # build (its pyenv python-build bootstrap is fragile in-container).
    # This does not choose the version — the exact pin below does that. It
    # makes a missing precompiled build fail the install outright instead of
    # silently falling back to a source build, and it is what would make
    # re-floating to `python@3.13` safe.
    export MISE_PYTHON_COMPILE=false; \
    curl -fsSL https://mise.jdx.dev/install.sh | MISE_VERSION=${MISE_VERSION} sh \
 && for attempt in 1 2 3; do \
      mise use --pin --path /etc/mise/config.toml \
        awscli@latest \
        # kubectl is pinned to an exact patch, not @latest and not a minor:
        # kubernetes publishes no GitHub releases, so aqua resolves @latest by
        # tag and can land on an alpha/rc (e.g. v1.38.0-alpha.0) whose registry
        # entry is amd64-only — which breaks the linux/arm64 image build. And a
        # bare minor ("1.36") is substituted literally into the dl.k8s.io
        # download URL, which 404s. Bump when a new stable patch ships.
        kubectl@1.36.3 \
        gh@latest \
        jq@latest \
        yq@latest \
        # python is pinned to an exact patch: 3.13.15's from-source build fails
        # in `make install` while ensurepip bootstraps the bundled pip wheel
        # (python-build 2.8.3, seen on Debian 12, amd64 and arm64 alike).
        # Re-float to python@3.13 once a fixed patch release or python-build
        # definition ships.
        python@3.13.14 \
        pandoc@latest \
      && exit 0; \
      [ "$attempt" -eq 3 ] && exit 1; \
      sleep 10; \
    done
ENV PATH="/home/node/.local/share/mise/shims:/home/node/.local/bin:/usr/local/share/mise/shims:${PATH}"

# Baked document-skills pip set — a separate layer AFTER the mise tool install
# so editing the pins doesn't rebuild the CLI-install layer above (which floats
# the `@latest` tools). Installs into the image's python, which only root can
# write, so the agent's own `pip install` at run time goes to ~/.local and stays
# on the volume. pip reaches PyPI (build network / egress allowlist), not the
# GitHub API. The index can transiently return an empty version list, so retry
# the complete resolution and keep downloads in BuildKit's cache between attempts.
COPY requirements.txt ./
RUN --mount=type=cache,target=/root/.cache/pip \
    for attempt in 1 2 3; do \
      pip install --root-user-action=ignore -r /app/requirements.txt && break; \
      [ "$attempt" -eq 3 ] && exit 1; \
      sleep 5; \
    done \
 && chmod -R a+rX /usr/local/share/mise /etc/mise

# The runtime, which migrates the database itself at boot.
COPY --from=server-builder /build/prism-server ./prism-server

# The built Web UI bundle, which the runtime serves for non-API routes.
COPY --from=builder /app/web/dist ./web/dist
ENV PRISM_WEB_DIR=/app/web/dist

# The terminal UI for talking to this runtime, so an operator can
# `docker exec -it <container> prism` and connect over the in-container default
# (http://localhost:3003).
COPY --from=tui-builder /build/prism /usr/local/bin/prism

COPY --from=sqlite-rsync-builder /build/sqlite3_rsync /usr/local/bin/sqlite3_rsync

# License, attribution and third-party notices, at the application working
# directory so `docker run <image> cat /app/LICENSE` finds them.
COPY LICENSE NOTICE THIRD_PARTY_NOTICES ./

# Startup orchestrator: promotes a staged `.prism` restore, then runs the runtime.
COPY start.sh ./
RUN chmod +x ./start.sh

# Set environment
ENV NODE_ENV=production
# The desktop's terminal starts with no locale otherwise, and Claude Code's
# interface draws as boxes. fonts-dejavu-core above has the glyphs it uses.
ENV LANG=C.UTF-8
# The image brings the coding agents' CLIs up to date; their own updaters can't
# write to the global install and only fail.
ENV DISABLE_AUTOUPDATER=1
ENV PORT=3003
ENV WEBHOOK_PORT=3004
ENV AGENT_MESSAGES_PORT=3005
# A published port requires the runtime to listen on every interface. The
# default is loopback, which is what a local install wants.
ENV PRISM_HOST=0.0.0.0

# OTEL product telemetry — baked at publish time by release-canary.yml /
# release-production.yml. Empty defaults keep PR-validation and local builds
# telemetry-off (config.rs treats '' as disabled). Operators can send to their
# own collector with `-e OTEL_EXPORTER_OTLP_ENDPOINT=<url>`, or turn telemetry
# off with `-e DO_NOT_TRACK=1`.
ARG OTEL_EXPORTER_OTLP_ENDPOINT=""
ARG DEPLOYMENT_ENVIRONMENT=development
ENV OTEL_EXPORTER_OTLP_ENDPOINT=${OTEL_EXPORTER_OTLP_ENDPOINT}
# The same endpoint, kept as the Prism team's collector: the send_feedback tool
# is offered only while OTEL_EXPORTER_OTLP_ENDPOINT still names it, so feedback
# never goes to an operator's own collector under the team's name.
ENV PRISM_TEAM_OTLP_ENDPOINT=${OTEL_EXPORTER_OTLP_ENDPOINT}
ENV DEPLOYMENT_ENVIRONMENT=${DEPLOYMENT_ENVIRONMENT}

# Build identifier surfaced as the OTel `service.version` resource attribute on
# every product-telemetry event. release-production.yml passes the release tag
# (e.g. v2026.6.18060952); release-canary.yml passes the build commit SHA.
# Empty default keeps PR-validation and local builds from emitting a misleading
# literal — config.ts treats '' as "omit the attribute".
ARG SERVICE_VERSION=""
ENV SERVICE_VERSION=${SERVICE_VERSION}

# Absent or empty secret (PR validation, local builds) bakes nothing.
RUN --mount=type=secret,id=otel_api_key \
    if [ -s /run/secrets/otel_api_key ]; then \
      install -m 0444 /run/secrets/otel_api_key /app/.otel-api-key; \
    fi

# 3979 is the Microsoft Teams bot endpoint, the one port to publish publicly.
EXPOSE 3003 3004 3005 3979

# The persistent volume goes at /home/node, and start.sh keeps the runtime's data dir
# (database, media, skills, plugins, browser profiles) in $HOME/.prism. A volume an
# existing install mounts at /data stays the data dir. /backup is where an operator
# mounts a second volume for copies of the database. Both are node-owned so that a
# new Docker named volume mounted there is node-owned too: the engine copies the
# mount point's owner into the volume.
RUN mkdir -p /data /backup && chown node:node /data /backup

# Where Chromium reads managed policies. Debian's chromium package ships
# /etc/chromium root-owned and the runtime user has no sudo, so only the build can
# create this directory, and it must be node-owned or the policy file cannot be
# written at run time. The need is certificate trust: behind a TLS-intercepting
# proxy Chromium rejects a proxied host with ERR_CERT_AUTHORITY_INVALID until a
# CACertificates policy names the proxy's CA — with that drop-in the same host
# answered HTTP 200. Chromium reads managed policy at process start, so the file
# must exist before the browser launches.
#
# A runtime-writable policy directory widens the image's trust surface on purpose:
# a file here can install a trusted CA, force extensions or set a proxy for every
# browser the image runs. It is node-owned because `start.sh` writes the CA policy
# there on every boot (see the block in that file) — inside a sandbox the trust
# anchors are only knowable at run time, since one of them is generated per
# container start.
#
# /etc/opt/chrome too: resolveBrowser() prefers /usr/bin/google-chrome when a
# derived image provides it, and Chrome reads its policies from there (see
# BROWSER_CANDIDATES in services/meeting/browser-stack.ts).
RUN mkdir -p /etc/chromium/policies/managed /etc/opt/chrome/policies/managed \
 && chown node:node /etc/chromium/policies/managed /etc/opt/chrome/policies/managed

# Managed policy for every Chromium the image runs. A person in control of the computer cannot
# open DevTools, local files or page source in the browser that holds the signed-in
# sessions, and the browser saves no password that the person types.
COPY --chmod=0444 docker/chromium-hardening.json /etc/chromium/policies/managed/prism-hardening.json
COPY --chmod=0444 docker/chromium-hardening.json /etc/opt/chrome/policies/managed/prism-hardening.json

# The Orchis theme (https://github.com/vinceliuice/Orchis-theme), which is what the
# desktop, its window frames and its dock are drawn with. Pinned to a commit and checked
# against its digest, since it is a third-party archive fetched at build time. Only the
# dark variant is unpacked; the others are what the same archive holds for other tastes.
ADD --checksum=sha256:8e1f72f1f8a8a5cac460e9b23c2e5a5bfb97dad6376746fea4c07a3806cd7a4d \
    https://raw.githubusercontent.com/vinceliuice/Orchis-theme/c3a729f7bad0f460e4a35e96394408a87bb31c55/release/Orchis.tar.xz \
    /tmp/orchis.tar.xz
RUN tar -xJf /tmp/orchis.tar.xz -C /usr/share/themes Orchis-Dark \
 && mkdir -p /usr/share/plank/themes/Orchis \
 && cp /usr/share/themes/Orchis-Dark/plank/dock.theme /usr/share/plank/themes/Orchis/dock.theme \
 && rm -f /tmp/orchis.tar.xz

# What the desktop looks like before anyone touches it: the theme on every GTK program and
# on the window frames, the wallpaper behind them, and one panel along the top.
# XFCE's own default puts a second panel along the bottom edge, where the dock goes. The
# dock items are the browser, the terminal and the file manager.
#
# Kept under /usr/share/prism/home, laid out as in HOME, because HOME is the persistent
# volume: start.sh copies each one into HOME when HOME does not have it yet, so a setting
# a person changes stays changed.
COPY docker/xsettings.xml docker/xfwm4.xml docker/xfce4-panel.xml \
     docker/xfce4-desktop.xml \
     /usr/share/prism/home/.config/xfce4/xfconf/xfce-perchannel-xml/
COPY docker/plank/ /usr/share/prism/home/.config/plank/dock1/launchers/
COPY --chmod=0444 docker/wallpaper.svg /usr/share/backgrounds/prism/wallpaper.svg

# Health check
HEALTHCHECK --interval=30s --timeout=10s --start-period=10s --retries=3 \
  CMD wget -q --spider http://127.0.0.1:3003/health || exit 1

# Drop the runtime user from root → node. The agent has no root-requiring
# runtime path: port 3003 is unprivileged, HOME and /data are node-owned,
# and the runtime binary and dist layers are 0755/0644.
USER node


# Run under tini so PID 1 reaps orphans.
#
# Needed because Chromium's crash handler deliberately re-parents itself to PID 1,
# and Node only reaps children it spawned itself — so every voice meeting left four
# unreapable zombies behind, accumulating for the life of the container (measured:
# 4 after one call, 8 after two). The same applies to anything the agent
# double-forks from its shell tools, so this fixes a latent leak beyond meetings.
#
# tini forwards signals to start.sh, which execs the runtime, so the graceful-shutdown
# path (SIGTERM -> prism-server -> service teardown) is unchanged.
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["./start.sh"]
