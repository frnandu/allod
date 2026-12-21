# syntax=docker/dockerfile:1.7
# One rootless Archipelago app container, assembled from the images of one Allod build.
# CI passes them by digest (.github/workflows/archipelago-image.yml); for a local build
# use scripts/archipelago-image.sh. Build context: packaging/archipelago.
ARG DEBIAN_IMAGE=debian:bookworm-20261020-slim
ARG ALLOD_IMAGE
ARG LDK_IMAGE
ARG GOSSIP_IMAGE
ARG BITCOIN_IMAGE
ARG TOR_IMAGE
ARG CADDY_IMAGE=caddy:2.11.7-alpine
FROM ${ALLOD_IMAGE} AS allod
FROM ${LDK_IMAGE} AS ldk
FROM ${GOSSIP_IMAGE} AS gossip
FROM ${BITCOIN_IMAGE} AS bitcoin
FROM ${TOR_IMAGE} AS tor
FROM ${CADDY_IMAGE} AS caddy
# The image's caddy carries cap_net_bind_service as a file capability, which a container
# without capabilities and with no-new-privileges cannot exec. A plain copy has none.
RUN cp /usr/bin/caddy /usr/local/bin/caddy-plain

FROM ${DEBIAN_IMAGE}
RUN apt-get update \
 && apt-get install -y --no-install-recommends bash ca-certificates curl jq nginx openssl tini tor \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd -g 1000 allod \
 && useradd -u 1000 -g 1000 -M -d /data -s /usr/sbin/nologin allod \
 && mkdir -p /data /tmp/nginx /usr/local/lib/allod /usr/local/share/allod \
 && chown -R 1000:1000 /data /tmp/nginx \
 && ln -s /data/handoff /handoff \
 && ln -s /data/control /control
COPY --from=allod /usr/local/bin/allod /usr/local/bin/allod
COPY --from=ldk /usr/local/bin/ldk-server /usr/local/bin/ldk-server-cli /usr/local/bin/allod-chain-proxy /usr/local/bin/
COPY --from=ldk /usr/local/bin/ldk-entrypoint.sh /usr/local/bin/ldk-healthcheck.sh /usr/local/bin/ldk-restore-fence.sh /usr/local/bin/
COPY --from=ldk /usr/local/lib/allod/ /usr/local/lib/allod/
COPY --from=ldk /usr/local/share/allod/ldk-versions.json /usr/local/share/allod/ldk-versions.json
COPY --from=gossip /usr/local/bin/allod-gossip /usr/local/bin/allod-gossip
COPY --from=bitcoin /usr/local/bin/bitcoind /usr/local/bin/bitcoin-cli /usr/local/bin/
COPY --from=bitcoin /usr/local/bin/bitcoind-entrypoint.sh /usr/local/bin/assumeutxo.sh /usr/local/bin/sync-tuning.sh /usr/local/bin/prune-size.sh /usr/local/bin/sync-status.sh /usr/local/bin/blockfilters.sh /usr/local/bin/
COPY --from=caddy /usr/local/bin/caddy-plain /usr/local/bin/caddy
# Userspace WireGuard for the gateway tunnel (tunnel.sh): needs no capability.
ARG TARGETARCH
ARG WIREPROXY_VERSION=1.1.3
RUN case "${TARGETARCH:-amd64}" in \
      amd64) sum=e88c1d090740373fc606c1bafd81d9a5eadc642cce5667616e20e9d7a444f51c ;; \
      arm64) sum=370e00bd2167960d1ecd1c3c1439715bbaa94a0a110a2040468670c9af6021b6 ;; \
      *) echo "no wireproxy for ${TARGETARCH}" >&2; exit 1 ;; \
    esac \
 && curl -fsSL -o /tmp/wireproxy.tar.gz "https://github.com/windtf/wireproxy/releases/download/v${WIREPROXY_VERSION}/wireproxy_linux_${TARGETARCH:-amd64}.tar.gz" \
 && echo "$sum  /tmp/wireproxy.tar.gz" | sha256sum -c - \
 && tar -xzf /tmp/wireproxy.tar.gz -C /usr/local/bin wireproxy \
 && rm /tmp/wireproxy.tar.gz
COPY --from=tor /usr/local/bin/tor-entrypoint.sh /usr/local/bin/tor-entrypoint.sh
COPY start.sh /usr/local/bin/archy-allod-start
COPY run.sh /usr/local/bin/archy-allod-run
COPY tunnel.sh /usr/local/bin/archy-allod-tunnel
COPY Caddyfile /etc/caddy/Caddyfile
COPY nginx.conf signer-rewrite.conf /etc/nginx/
# bitcoind's entrypoint must take its data directory from BITCOIN_DATA_DIR: this container
# keeps every service's data under /data.
RUN chmod 0755 /usr/local/bin/archy-allod-start /usr/local/bin/archy-allod-run /usr/local/bin/archy-allod-tunnel \
 && grep -q 'BITCOIN_DATA_DIR' /usr/local/bin/bitcoind-entrypoint.sh
ENV ALLOD_PLATFORM=archipelago ALLOD_MODE=managed ALLOD_NETWORK=bitcoin \
    ALLOD_LISTEN=127.0.0.1:18029 ALLOD_DATA_DIR=/data/allod \
    ALLOD_HANDOFF_DIR=/handoff ALLOD_CONTROL_DIR=/control \
    ALLOD_LDK_SERVER_ADDRESS=127.0.0.1:3536 \
    ALLOD_GOSSIP_SIDECAR_URL=http://127.0.0.1:8090/status \
    ALLOD_LIGHTNING_HOST_PORT=9738 \
    ALLOD_TUNNEL_DIR=/data/tunnel TUNNEL_DIR=/data/tunnel \
    ALLOD_TOR_DIR=/data/tor-control ALLOD_TOR_PROXY=127.0.0.1:9050 \
    LDK_TOR_PROXY=127.0.0.1:9050 ALLOD_GOSSIP_TOR_PROXY=127.0.0.1:9050 \
    LDK_NETWORK=bitcoin LDK_LISTEN=0.0.0.0:9735 \
    LDK_GRPC_ADDRESS=127.0.0.1:3536 LDK_TLS_HOSTS=localhost,127.0.0.1 \
    LDK_RGS_URL=http://127.0.0.1:8090/snapshot LDK_SEED_HANDOFF=true \
    ALLOD_GOSSIP_NETWORK=bitcoin ALLOD_GOSSIP_VERIFY=auto \
    BITCOIN_NETWORK=bitcoin BITCOIN_PRUNE=auto BITCOIN_DBCACHE=450 \
    BITCOIN_DATA_DIR=/data/bitcoin SYNC_DATA=/data/bitcoin FASTSYNC_DATA=/data/bitcoin
# Updates from the web UI (crates/allod-core/src/self_update.rs) replace /usr/local,
# /etc/caddy and /etc/nginx; the base image and its packages stay. RUNTIME is the generation
# of what stays, `needs` the lowest one this image's programs work with. Raise both when a
# release needs a newer Debian, a new package, or new container settings (manifest.yml);
# such a release reaches a node only through Archipelago's catalog.
ENV ALLOD_SELF_UPDATE_RUNTIME=1
LABEL me.allod.self-update.needs=1
# The defaults above, so that an update can replace them with its own.
RUN env | grep -E '^(ALLOD|LDK|BITCOIN|TUNNEL|SYNC|FASTSYNC)_' | sort >/usr/local/share/allod/image-env
USER 1000:1000
# Shown in Settings; declared last so a new version only adds this layer.
ARG ALLOD_BUILD_VERSION=""
ENV ALLOD_BUILD_VERSION=${ALLOD_BUILD_VERSION}
EXPOSE 8029 9735
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/archy-allod-start"]
