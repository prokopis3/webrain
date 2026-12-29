# syntax=docker/dockerfile:1
# webrain — self-contained MCP browser-automation server.
#
# Build from the repo root (the build context must be the repo root so the
# workspace crates are visible):
#
#   docker build -f docker/Dockerfile -t webrain .
#   docker run -p 9223:9223 webrain mcp --http 9223
#   docker compose -f docker/docker-compose.yml up -d
#
# Multi-arch:
#   docker buildx build --platform=linux/amd64,linux/arm64 -t ghcr.io/prokopis3/webrain -f docker/Dockerfile .

# ── Build stage ─────────────────────────────────────────────────
# Pinned to a concrete minor version (not a floating `latest`) so rebuilds are
# reproducible. (A full @sha256: digest pin is the next step — obtain it with
# `docker buildx imagetools inspect rust:1.100-slim-bookworm`.)
#
# Debian, not Alpine; 1.100, not 1.85. Three independent reasons:
#   * this toolchain must MATCH THE RUNTIME. The builder's libc decides the
#     binary's libc, and the runtime has to be glibc so it can exec Obscura
#     (see the runtime stage). A musl-built binary in a glibc image is a
#     mismatch waiting to surface at the first browser launch.
#   * the workspace resolves deps needing current stable rustc, so the old
#     1.85 toolchain fails `cargo build --release` outright.
#   * the workspace `rust-version` is 1.100 (the current stable toolchain; the
#     optional `chat` feature's SDK declares a lower floor), and cargo refuses
#     to build a package below its declared rust-version — so older bases fail
#     even with chat off.
# `musl-dev` is gone with Alpine: it was there to link against musl, which is
# exactly what we no longer want.
FROM rust:1.100-slim-bookworm AS builder
# BuildKit's automatic platform args exist only in the global scope BEFORE the
# first FROM, so `$TARGETARCH` used inside a stage without redeclaring it here
# expands to EMPTY. That silently collapsed the target cache below into one
# shared key for every architecture, which is the opposite of what its comment
# claims. Docker's own lint flagged it (UndefinedVar, line 49).
ARG TARGETARCH
# Which cargo features to compile in. `pdfium` is the default (bounding-box
# rasterisation); `chat` adds the ~135 MB Copilot runtime and links OS OpenSSL,
# so it is opt-in:  docker build --build-arg FEATURES=pdfium,chat …
ARG FEATURES=pdfium
# Link-time/build-time deps. The slim Rust image normally already carries gcc,
# but installing them explicitly means a future base change cannot remove one
# silently and surface as an unexplained link error. `libssl-dev` is for the
# optional `chat` feature, which links OS OpenSSL 3 rather than a vendored copy.
# `git`, `cmake`, `make`, `g++` and `libclang-dev` are required by `btls-sys`
# (wreq's BoringSSL backend): its build script runs git on the vendored
# BoringSSL tree, builds it with CMake/make, and runs bindgen against libclang,
# so the Linux image fails before linking without them.
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc g++ libc6-dev pkg-config libssl-dev git cmake make libclang-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
# Copy only the workspace manifests + crate sources — the previous `COPY . .`
# baked the entire repo into the image layers and invalidated this layer on any
# repo change, forcing a full recompile. (Secrets are already excluded via
# .dockerignore's .env*/key patterns.)
COPY Cargo.toml Cargo.lock ./
COPY webrain-core webrain-core
COPY webrain-mcp webrain-mcp
COPY webrain-cli webrain-cli
# `webrain-core/src/skills.rs` embeds these with `include_str!("../../skills/…")`,
# so they are compiled INTO the binary — not a runtime asset. Leaving them out of
# the context fails `cargo build` with 16 "couldn't read skills/webrain/…" errors,
# which is what silently kept every image after 0.12.1 from ever being published.
COPY skills skills
# Reuse the cargo registry + target caches across builds (BuildKit) so a source
# change doesn't recompile the whole dependency tree. The target cache is keyed
# by TARGETARCH so amd64/arm64 artifacts never mix, and the built binary is
# copied OUT of the ephemeral cache mount within the same RUN (a cache mount's
# contents are discarded when the RUN ends and never reach the image layer).
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target,id=webrain-target-$TARGETARCH \
    cargo build --release --bin webrain --features "$FEATURES" \
    && cp /app/target/release/webrain /app/webrain

# ── Runtime stage ───────────────────────────────────────────────
# Debian, not Alpine, and for a MEASURED reason: this image has to EXEC the
# browser engines, and Obscura's Linux release is `x86_64-unknown-linux-gnu`,
# which needs glibc >= 2.35. A musl base cannot exec it at all, so the failure
# would land per browser session, at exec, and never at build.
#   $ docker run --rm alpine:3.21    sh -c 'ldd --version'  -> musl libc (x86_64)
#   $ docker run --rm debian:12-slim sh -c 'ldd --version'  -> glibc 2.36
FROM debian:12-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates chromium \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/webrain /usr/local/bin/webrain
# ponytail: intentionally runs as root for now — Chromium refuses to start as a
# non-root user without --no-sandbox, and launch.rs doesn't pass it yet. Adding
# a `USER webrain` here would silently break browser launches.
# Do that together with --no-sandbox handling in launch.rs (and remap the
# /root/.config + /root/.cache volumes in docker-compose.yml) when the sandbox
# story is settled.
#
# OCI labels: image metadata for local inspection and OCI consumers. GHCR's
# package page reads the manifest-index annotation set by engine-image.yml, not
# these labels — keep the description text in sync with IMAGE_DESCRIPTION there.
# VERSION is passed by engine-image.yml from the release tag; a local
# `docker build` leaves it at "dev".
ARG VERSION=dev
LABEL org.opencontainers.image.title="webrain" \
      org.opencontainers.image.description="Portable MCP browser-automation and web-scraping server: 19 tools, three engines and any external CDP endpoint, one binary, any OS." \
      org.opencontainers.image.source="https://github.com/prokopis3/webrain" \
      org.opencontainers.image.url="https://github.com/prokopis3/webrain" \
      org.opencontainers.image.documentation="https://github.com/prokopis3/webrain/blob/main/README.md" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${VERSION}"
EXPOSE 9223
ENTRYPOINT ["webrain"]
CMD ["mcp", "--http", "9223"]
