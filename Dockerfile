# syntax=docker/dockerfile:1
#
# VEDA — single multi-stage Dockerfile (base -> dev -> build -> prod).
#
#   base   bare minimum shared runtime dependencies + non-root user. Never shipped directly.
#   dev    minimal Rust dev container (extends base): mise + minimal Rust + clippy/rustfmt/cargo-audit/gitleaks.
#          Source is bind-mounted at /workspace at runtime. Never shipped.
#   build  release builder (extends dev): compiles workspace release binaries. Never shipped.
#   prod   minimal runtime image (extends base): carries only compiled binaries + runtime libs.
#
# Build or shell into any stage via the Makefile:
#   make build-base  / make shell-base
#   make build-dev   / make shell-dev   (or `make shell`)
#   make build-stage / make shell-build
#   make build       / make shell-prod

# =============================================================================
# Stage 0: base — shared runtime dependencies + non-root user
# =============================================================================
FROM debian:bookworm-slim AS base

ARG USERNAME=dev
ARG USER_UID=1000
ARG USER_GID=1000

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        adb \
        bluez \
        ca-certificates \
        curl \
        libssl3 \
        libsqlite3-0 \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/archives/* /usr/share/doc/* /usr/share/man/*

RUN groupadd --gid ${USER_GID} ${USERNAME} \
    && useradd --uid ${USER_UID} --gid ${USER_GID} -m -s /bin/bash ${USERNAME}

WORKDIR /workspace
USER ${USERNAME}

# =============================================================================
# Stage 1: dev — minimal Rust development toolchain (extends base, never shipped)
# =============================================================================
FROM base AS dev

USER root

ARG OPENTUI_VERSION=0.9.17
ARG TARGETARCH=amd64

ENV MISE_DATA_DIR=/opt/mise \
    MISE_CONFIG_DIR=/opt/mise/config \
    MISE_CACHE_DIR=/opt/mise/cache \
    MISE_SHIMS_DIR=/opt/mise/shims \
    MISE_GLOBAL_CONFIG_FILE=/opt/mise/config/config.toml \
    MISE_TRUSTED_CONFIG_PATHS="/opt/mise/config:/workspace:/src" \
    OPENTUI_LIB_DIR=/opt/opentui \
    CARGO_HOME=/opt/cargo \
    RUSTUP_HOME=/opt/rustup \
    PATH="/opt/mise/shims:/opt/cargo/bin:/usr/local/bin:/usr/bin:/bin"

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        curl \
        git \
        gcc \
        libc6-dev \
        pkg-config \
        libssl-dev \
        libsqlite3-dev \
        sqlite3 \
        unzip \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/archives/* /usr/share/doc/* /usr/share/man/*

ARG OPENTUI_SHA256_X64=1b0b60821192abe843acba8559d453c62ddfbdf11680c2cbdf6d34290039fb19
ARG OPENTUI_SHA256_ARM64=67849b3d9486bc63e0c9713cf1df270b9f4f907c11dffe5541dc4ccd0f94811b

RUN case "${TARGETARCH}" in \
        amd64) OT_ARCH="x64"; OT_SHA256="${OPENTUI_SHA256_X64}" ;; \
        arm64) OT_ARCH="arm64"; OT_SHA256="${OPENTUI_SHA256_ARM64}" ;; \
        *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac \
    && test -n "${OT_SHA256}" \
    && mkdir -p /opt/opentui \
    && curl -fsSL "https://github.com/anomalyco/opentui/releases/download/v${OPENTUI_VERSION}/opentui-native-v${OPENTUI_VERSION}-linux-${OT_ARCH}.zip" -o /tmp/opentui.zip \
    && echo "${OT_SHA256}  /tmp/opentui.zip" | sha256sum -c - \
    && unzip -q /tmp/opentui.zip -d /opt/opentui \
    && rm -f /tmp/opentui.zip \
    && chmod -R a+rX /opt/opentui

RUN curl -fsSL https://mise.run | MISE_INSTALL_PATH=/usr/local/bin/mise sh

# Install mise.toml as global config so shims resolve from any directory.
COPY mise.toml /opt/mise/config/config.toml

RUN mkdir -p /opt/mise/config /opt/mise/cache /opt/cargo/registry /opt/cargo/git /opt/rustup \
    && mise trust /opt/mise/config/config.toml \
    && mise install \
    && rm -rf /opt/mise/cache/* /opt/cargo/registry/* /opt/cargo/git/* /tmp/* \
    && chown -R ${USER_UID}:${USER_GID} /opt/mise/cache /opt/cargo/registry /opt/cargo/git \
    && chmod -R a+rX /opt/mise /opt/cargo /opt/rustup \
    && chmod -R a+rwX /opt/mise/cache /opt/cargo/registry /opt/cargo/git \
    && chmod a+rwX /opt/cargo

WORKDIR /workspace
USER ${USERNAME}
CMD ["/bin/bash"]

# =============================================================================
# Stage 2: build — release compilation stage (extends dev, never shipped)
# =============================================================================
FROM dev AS build

ARG APP_VERSION=dev
ARG USER_UID=1000
ARG USER_GID=1000
ENV VEDA_VERSION=${APP_VERSION}

WORKDIR /src
COPY --chown=${USER_UID}:${USER_GID} Cargo.toml Cargo.lock ./
COPY --chown=${USER_UID}:${USER_GID} crates/veda-plugin-sdk/Cargo.toml crates/veda-plugin-sdk/Cargo.toml
COPY --chown=${USER_UID}:${USER_GID} crates/veda-core/Cargo.toml crates/veda-core/Cargo.toml
COPY --chown=${USER_UID}:${USER_GID} crates/veda-obd/Cargo.toml crates/veda-obd/Cargo.toml
COPY --chown=${USER_UID}:${USER_GID} crates/veda-cli/Cargo.toml crates/veda-cli/Cargo.toml
COPY --chown=${USER_UID}:${USER_GID} crates/veda-tui/Cargo.toml crates/veda-tui/Cargo.toml
COPY --chown=${USER_UID}:${USER_GID} crates/veda-web/Cargo.toml crates/veda-web/Cargo.toml
COPY --chown=${USER_UID}:${USER_GID} crates/veda-web/build.rs crates/veda-web/build.rs

# Pre-compile all workspace dependencies into a cacheable Docker layer so CI
# (`cache-to: type=gha`) only recompiles the VEDA crates on source edits.
RUN --mount=type=cache,id=veda-cargo-registry,target=/opt/cargo/registry,uid=${USER_UID},gid=${USER_GID} \
    --mount=type=cache,id=veda-cargo-git,target=/opt/cargo/git,uid=${USER_UID},gid=${USER_GID} \
    mkdir -p \
        crates/veda-plugin-sdk/src \
        crates/veda-core/src \
        crates/veda-obd/src \
        crates/veda-cli/src \
        crates/veda-tui/src \
        crates/veda-web/src \
        crates/veda-web/database/migrations \
        crates/veda-web/resources/views \
    && printf 'pub fn _stub() {}\n' > crates/veda-plugin-sdk/src/lib.rs \
    && printf 'pub fn _stub() {}\n' > crates/veda-core/src/lib.rs \
    && printf 'pub fn _stub() {}\n' > crates/veda-obd/src/lib.rs \
    && printf 'fn main() {}\n' > crates/veda-cli/src/main.rs \
    && printf 'pub fn _stub() {}\n' > crates/veda-tui/src/lib.rs \
    && printf 'fn main() {}\n' > crates/veda-tui/src/main.rs \
    && printf 'pub fn _stub() {}\n' > crates/veda-web/src/lib.rs \
    && printf 'fn main() {}\n' > crates/veda-web/src/main.rs \
    && cargo build --workspace --release \
    && rm -rf \
        crates/veda-plugin-sdk/src \
        crates/veda-core/src \
        crates/veda-obd/src \
        crates/veda-cli/src \
        crates/veda-tui/src \
        crates/veda-web/src \
        target/release/.fingerprint/veda-* \
        target/release/deps/libveda_* \
        target/release/deps/veda*

COPY --chown=${USER_UID}:${USER_GID} crates/ ./crates/

RUN --mount=type=cache,id=veda-cargo-registry,target=/opt/cargo/registry,uid=${USER_UID},gid=${USER_GID} \
    --mount=type=cache,id=veda-cargo-git,target=/opt/cargo/git,uid=${USER_UID},gid=${USER_GID} \
    cargo build --workspace --release \
    && mkdir -p /src/out \
    && cp /src/target/release/veda /src/target/release/veda-tui /src/target/release/veda-web /src/out/

# =============================================================================
# Stage 3: prod — minimal runtime image (extends base, zero dev/SDK tools)
# =============================================================================
FROM base AS prod

WORKDIR /app
COPY --from=build /src/out/ /app/bin/

ENV PATH="/app/bin:/usr/local/bin:/usr/bin:/bin"

USER ${USERNAME}
EXPOSE 8000
ENTRYPOINT ["sh", "-c", "if [ -x /app/bin/veda-web ]; then exec /app/bin/veda-web \"$@\"; else echo 'VEDA prod binary not built yet (scaffold crates/veda-web first).' >&2; exit 1; fi", "--"]
