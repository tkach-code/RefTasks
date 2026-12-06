# syntax=docker/dockerfile:1
#
# Task Board image for linux/amd64 and linux/arm64 (for example a Raspberry Pi with a
# 64-bit OS). Build it with `make docker-build`; see README "Docker".
#

ARG RUST_VERSION=1.100.0
ARG DEBIAN=bookworm
ARG DEBIAN_SLIM=bookworm-20261123-slim

# ---------- Tools: Rust targets, the arm64 C toolchain, cargo-leptos ----------
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-${DEBIAN} AS tools
RUN rustup target add wasm32-unknown-unknown x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
RUN apt-get update \
    && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
    && rm -rf /var/lib/apt/lists/*
RUN cargo install cargo-leptos --version 0.3.13 --locked
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar

# ---------- Build: release server for the target platform, plus the site ----------
FROM tools AS build
ARG TARGETARCH
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=task-board-registry-${TARGETARCH} \
    --mount=type=cache,target=/src/target,id=task-board-target-${TARGETARCH} \
    --mount=type=cache,target=/root/.cache,id=task-board-tools-${TARGETARCH} \
    set -eu; \
    case "$TARGETARCH" in \
        amd64) triple=x86_64-unknown-linux-gnu ;; \
        arm64) triple=aarch64-unknown-linux-gnu ;; \
        *) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    LEPTOS_BIN_TARGET_TRIPLE="$triple" cargo leptos build --release; \
    mkdir -p /out; \
    cp "target/$triple/release/task-board" /out/task-board; \
    cp "target/$triple/release/hash.txt" /out/hash.txt; \
    cp -r target/site /out/site

# ---------- Runtime ----------
FROM debian:${DEBIAN_SLIM}
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin app \
    && mkdir -p /data \
    && chown app /data
WORKDIR /app
COPY --from=build /out/task-board /app/task-board
COPY --from=build /out/site /app/site
COPY --from=build /out/hash.txt /app/hash.txt

ENV LEPTOS_OUTPUT_NAME=task-board \
    LEPTOS_SITE_ROOT=site \
    LEPTOS_SITE_PKG_DIR=pkg \
    LEPTOS_SITE_ADDR=0.0.0.0:3344 \
    LEPTOS_RELOAD_PORT=3001 \
    LEPTOS_ENV=PROD \
    LEPTOS_HASH_FILES=true \
    DATABASE_PATH=/data/task-board.db \
    RP_ID=localhost \
    RP_ORIGIN=http://localhost:3344 \
    RUST_LOG=info,sqlx=warn

USER app
EXPOSE 3344
VOLUME ["/data"]
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["/app/task-board", "--health-check"]
CMD ["/app/task-board"]
