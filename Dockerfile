# syntax=docker/dockerfile:1
#
# VEDA — single multi-stage Dockerfile (base -> dev -> build -> prod).
#
#   base   bare minimum shared OS + non-root user. Never shipped directly.
#   dev    minimal Rust dev container (extends base): mise + minimal Rust + mold + clippy/rustfmt/cargo-audit/gitleaks.
#          Source is bind-mounted at /workspace at runtime. Never shipped.
#   build  release builder (extends dev): compiles workspace release/dist binaries using BuildKit cache mounts.
#   prod   minimal runtime image (extends base): adds runtime hardware tools (adb, bluez) + compiled binaries only.
#
# Build or shell into any stage via the Makefile:
#   make build-base  / make shell-base
#   make build-dev   / make shell-dev   (or `make shell`)
#   make build-stage / make shell-build
#   make build       / make shell-prod

# =============================================================================
# Stage 0: base — bare minimum shared runtime dependencies + non-root user
# =============================================================================
FROM debian:bookworm-slim AS base

ARG USERNAME=dev
ARG USER_UID=1000
ARG USER_GID=1000

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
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
# Stage 1: dev — minimal Rust development toolchain + mold linker (extends base)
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
        mold \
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

# Configure mold as the Linux linker without affecting wasm32-wasip1 cross-compilation.
RUN mkdir -p /opt/mise/config /opt/mise/cache /opt/cargo/registry /opt/cargo/git /opt/rustup \
    && printf '[target.x86_64-unknown-linux-gnu]\nrustflags = ["-C", "link-arg=-fuse-ld=mold"]\n\n[target.aarch64-unknown-linux-gnu]\nrustflags = ["-C", "link-arg=-fuse-ld=mold"]\n' > /opt/cargo/config.toml \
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
# Stage 2: build — release/dist compilation stage with GHA-cacheable deps layer
# =============================================================================
FROM dev AS build

ARG CARGO_PROFILE=release
ARG USER_UID=1000
ARG USER_GID=1000

WORKDIR /src

# 1. Pre-compile third-party workspace dependencies into a real Docker layer so
#    GitHub Actions BuildKit cache (type=gha,mode=max) persists all compiled crates
#    across CI runs without rebuilding from scratch on every source edit.
COPY --chown=${USER_UID}:${USER_GID} Cargo.toml Cargo.lock ./
COPY --chown=${USER_UID}:${USER_GID} crates/veda-plugin-sdk/Cargo.toml ./crates/veda-plugin-sdk/
COPY --chown=${USER_UID}:${USER_GID} crates/veda-core/Cargo.toml ./crates/veda-core/
COPY --chown=${USER_UID}:${USER_GID} crates/veda-obd/Cargo.toml ./crates/veda-obd/
COPY --chown=${USER_UID}:${USER_GID} crates/veda-cli/Cargo.toml ./crates/veda-cli/
COPY --chown=${USER_UID}:${USER_GID} crates/veda-tui/Cargo.toml ./crates/veda-tui/
COPY --chown=${USER_UID}:${USER_GID} crates/veda-web/Cargo.toml ./crates/veda-web/

RUN --mount=type=cache,id=veda-cargo-registry,target=/opt/cargo/registry,uid=${USER_UID},gid=${USER_GID} \
    --mount=type=cache,id=veda-cargo-git,target=/opt/cargo/git,uid=${USER_UID},gid=${USER_GID} \
    mkdir -p \
        crates/veda-plugin-sdk/src \
        crates/veda-core/src \
        crates/veda-obd/src \
        crates/veda-cli/src \
        crates/veda-tui/src \
        crates/veda-web/src \
    && touch \
        crates/veda-plugin-sdk/src/lib.rs \
        crates/veda-core/src/lib.rs \
        crates/veda-obd/src/lib.rs \
        crates/veda-tui/src/lib.rs \
        crates/veda-web/src/lib.rs \
    && printf 'fn main() {}\n' | tee \
        crates/veda-cli/src/main.rs \
        crates/veda-tui/src/main.rs \
        crates/veda-web/src/main.rs >/dev/null \
    && cargo build --workspace --profile "${CARGO_PROFILE}" \
    && rm -rf \
        crates/*/src \
        "/src/target/${CARGO_PROFILE}/.fingerprint/veda-"* \
        "/src/target/${CARGO_PROFILE}/deps/libveda"* \
        "/src/target/${CARGO_PROFILE}/deps/veda"* \
        "/src/target/${CARGO_PROFILE}/veda"*

# 2. Declare APP_VERSION after the deps layer so per-commit SHAs never bust it.
ARG APP_VERSION=dev
ENV VEDA_VERSION=${APP_VERSION}

COPY --chown=${USER_UID}:${USER_GID} crates/ ./crates/

RUN --mount=type=cache,id=veda-cargo-registry,target=/opt/cargo/registry,uid=${USER_UID},gid=${USER_GID} \
    --mount=type=cache,id=veda-cargo-git,target=/opt/cargo/git,uid=${USER_UID},gid=${USER_GID} \
    cargo build --workspace --profile "${CARGO_PROFILE}" \
    && mkdir -p /src/out \
    && cp "/src/target/${CARGO_PROFILE}/veda" "/src/target/${CARGO_PROFILE}/veda-tui" "/src/target/${CARGO_PROFILE}/veda-web" /src/out/

# =============================================================================
# Stage 3: prod — minimal runtime image (extends base, zero dev/SDK tools)
# =============================================================================
FROM base AS prod

ARG USERNAME=dev

# Runtime-only hardware helpers (ADB + BlueZ CLI) stay in prod so tweaking them
# never invalidates the dev Rust toolchain layer.
USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        adb \
        bluez \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/archives/* /usr/share/doc/* /usr/share/man/*

WORKDIR /app
COPY --from=build /src/out/ /app/bin/

ENV PATH="/app/bin:/usr/local/bin:/usr/bin:/bin"

USER ${USERNAME}
EXPOSE 8000
ENTRYPOINT ["sh", "-c", "if [ -x /app/bin/veda-web ]; then exec /app/bin/veda-web \"$@\"; else echo 'VEDA prod binary not built yet (scaffold crates/veda-web first).' >&2; exit 1; fi", "--"]
