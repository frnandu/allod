# syntax=docker/dockerfile:1.10
# ldk-server built from a pinned revision of upstream main (on LDK Node v0.8.0-rc.1).
# The pin is the LDK_SERVER_REV default below. Every build reads it from here —
# Compose, the release workflow, and a plain `docker build` — so nothing else needs
# to repeat it (Cargo.toml carries the same commit for ldk-server-client).
# Build context: repository root (for the entrypoint scripts).

ARG RUST_IMAGE=rust:1.95.0-bookworm
ARG DEBIAN_IMAGE=debian:bookworm-20261020-slim
# Where to fetch the pinned revision from. Git accepts a local path as well as a URL, so
# LDK_SERVER_REPO=/path/to/ldk-server builds from a checkout when offline.
ARG LDK_SERVER_REPO=https://github.com/lightningdevkit/ldk-server.git
ARG LDK_SERVER_REV=e355309443c83304e517ef147dbf89a2669f94a6
# Where the ldk-server binaries come from: the `build` stage below (default), or an
# earlier image of the same pin. CI passes `allod-ldk-server:ldk-<rev>` when it exists, so
# only the runtime stage (packages, entrypoint scripts) is rebuilt and the scripts are
# always current.
ARG LDK_BINARIES=build

FROM ${RUST_IMAGE} AS source
ARG LDK_SERVER_REPO
ARG LDK_SERVER_REV
WORKDIR /src
RUN git init -q . \
 && git remote add origin "${LDK_SERVER_REPO}" \
 && { git fetch -q --depth 1 origin "${LDK_SERVER_REV}" || git fetch -q origin; } \
 && git checkout -q --detach "${LDK_SERVER_REV}" \
 && rm -rf .git

# The ldk-node and rust-lightning versions in the pin's Cargo.lock, for Allod's node page.
# A stage of its own: images that reuse earlier binaries (LDK_BINARIES) get it as well.
FROM source AS versions
COPY images/ldk-server/ldk-versions.awk /tmp/
RUN awk -f /tmp/ldk-versions.awk Cargo.lock >/versions.json && cat /versions.json

# allod-chain-proxy (crates/allod-chain-proxy): answers ldk-server's chain calls while
# bitcoind holds its chain lock (background validation after a fast sync). Built from the
# Allod workspace at this commit, so it follows Allod's code, not the ldk-server pin.
FROM ${RUST_IMAGE} AS chain-proxy
WORKDIR /src
ARG TARGETARCH
ARG CARGO_PROFILE=release
ENV CARGO_NET_GIT_FETCH_WITH_CLI=true
COPY images/install-sccache.sh images/cargo-sccache.sh /usr/local/bin/
RUN install-sccache.sh "$TARGETARCH" || echo "sccache not installed" >&2
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
# Only allod-chain-proxy is built from it; scripts/image-hash.sh counts on that.
COPY crates crates
# target/ is a cache mount: only this small crate and its dependencies are compiled, and
# a rebuild after an Allod change reuses them. The binary itself lands in the layer.
RUN --mount=type=cache,target=/src/target,id=chain-proxy-target \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=secret,id=ACTIONS_RESULTS_URL,env=ACTIONS_RESULTS_URL \
    --mount=type=secret,id=ACTIONS_RUNTIME_TOKEN,env=ACTIONS_RUNTIME_TOKEN \
    set -eu; \
    case "$CARGO_PROFILE" in release|fast-release) ;; *) echo "unsupported CARGO_PROFILE $CARGO_PROFILE" >&2; exit 1 ;; esac; \
    # cargo trusts file times, which a cached COPY layer keeps; the target mount may hold
    # a build of other sources, newer than them (see allod.Dockerfile): touch the crate
    # unless its content and cargo fingerprints are what the last build here left.
    built="target/$CARGO_PROFILE/.allod-sources"; \
    fp() { find "target/$CARGO_PROFILE/.fingerprint" -maxdepth 2 -path "*/allod-chain-proxy-*/*" -type f -printf '%P %T@\n' 2>/dev/null | sort | sha256sum | cut -c1-16; }; \
    sum=$(find crates/allod-chain-proxy -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -c1-64); \
    grep -qxF "$sum $(fp)" "$built" 2>/dev/null || find crates/allod-chain-proxy -type f -exec touch {} +; \
    cargo-sccache.sh build --profile "$CARGO_PROFILE" --locked -p allod-chain-proxy \
 && echo "$sum $(fp)" > "$built" \
 && install -m 0755 "target/$CARGO_PROFILE/allod-chain-proxy" /usr/local/bin/

FROM source AS build
ARG LDK_SERVER_REV
# .git is gone, so ldk-server's build.rs cannot read HEAD. Give it the pin explicitly so
# `--version` and GetNodeInfo report "<cargo version> (<commit>)" instead of "(unknown)".
ENV GIT_HASH=${LDK_SERVER_REV}
# Cargo's built-in Git fetch fails to resolve the pinned rust-lightning commit from
# GitHub's mirror. Git CLI fetches that exact commit by SHA.
ENV CARGO_NET_GIT_FETCH_WITH_CLI=true
ARG TARGETARCH
COPY images/install-sccache.sh images/cargo-sccache.sh /usr/local/bin/
# Optional: offline builds carry on without sccache (a bad checksum installs nothing).
RUN install-sccache.sh "$TARGETARCH" || echo "sccache not installed" >&2
# "release" (upstream's profile: fat LTO) for published images; "fast-release" for nightly
# images keeps the release profile but without LTO and with parallel codegen.
ARG CARGO_PROFILE=release
# No cache mount on target: the compiled artifacts must live in the layer, otherwise the
# GitHub Actions cache (deploy/compose.ci.yaml) restores an empty target/ and rebuilds.
# The optional ACTIONS_* secrets turn on sccache (images/cargo-sccache.sh).
# sharing=locked: the Allod and ldk-server builds both check out the same pinned
# rust-lightning commit into these caches; built in parallel (the regtest stack) they
# corrupted each other's checkout.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=secret,id=ACTIONS_RESULTS_URL,env=ACTIONS_RESULTS_URL \
    --mount=type=secret,id=ACTIONS_RUNTIME_TOKEN,env=ACTIONS_RUNTIME_TOKEN \
    set -eu; \
    case "$CARGO_PROFILE" in \
      release) set -- ;; \
      fast-release) set -- --config profile.release.lto=false --config profile.release.codegen-units=16 ;; \
      *) echo "unsupported CARGO_PROFILE $CARGO_PROFILE" >&2; exit 1 ;; \
    esac; \
    cargo-sccache.sh build --release --locked "$@" -p ldk-server -p ldk-server-cli \
 && install -m 0755 target/release/ldk-server target/release/ldk-server-cli /usr/local/bin/

FROM ${LDK_BINARIES} AS binaries

FROM ${DEBIAN_IMAGE}
RUN apt-get update \
 && apt-get install -y --no-install-recommends bash ca-certificates curl jq tini \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd -g 1000 allod && useradd -u 1000 -g 1000 -M -d /data -s /usr/sbin/nologin allod \
 && mkdir -p /data /handoff /export && chown 1000:1000 /data /handoff /export
COPY --from=binaries /usr/local/bin/ldk-server /usr/local/bin/ldk-server-cli /usr/local/bin/
COPY --from=chain-proxy /usr/local/bin/allod-chain-proxy /usr/local/bin/
COPY --from=versions /versions.json /usr/local/share/allod/ldk-versions.json
COPY images/ldk-server/ldk-entrypoint.sh images/ldk-server/ldk-healthcheck.sh \
     images/ldk-server/ldk-restore-fence.sh /usr/local/bin/
COPY images/ldk-server/ldk-rpc.sh images/ldk-server/ldk-chain-problem.sh images/ldk-server/ldk-lsps2.sh images/ldk-server/ldk-announce.sh \
     images/ldk-server/ldk-electrum.sh images/ldk-server/ldk-payment-retry.sh /usr/local/lib/allod/
USER 1000:1000
VOLUME ["/data"]
EXPOSE 9735 3536
HEALTHCHECK --interval=15s --timeout=10s --start-period=30s --retries=5 \
  CMD ["/usr/local/bin/ldk-healthcheck.sh"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/ldk-entrypoint.sh"]
