# syntax=docker/dockerfile:1.7
# One rootless Archipelago app container, assembled from the images of one Allod build.
# CI passes them by digest (.github/workflows/archipelago-image.yml); for a local build
# use scripts/archipelago-image.sh. Build context: packaging/archipelago.
ARG DEBIAN_IMAGE=debian:bookworm-20261020-slim
ARG ALLOD_IMAGE
ARG LDK_IMAGE
ARG GOSSIP_IMAGE
ARG BITCOIN_IMAGE
FROM ${ALLOD_IMAGE} AS allod
FROM ${LDK_IMAGE} AS ldk
FROM ${GOSSIP_IMAGE} AS gossip
FROM ${BITCOIN_IMAGE} AS bitcoin

FROM ${DEBIAN_IMAGE}
RUN apt-get update \
 && apt-get install -y --no-install-recommends bash ca-certificates curl jq nginx openssl tini \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd -g 1000 allod \
 && useradd -u 1000 -g 1000 -M -d /data -s /usr/sbin/nologin allod \
 && mkdir -p /data /tmp/nginx /usr/local/lib/allod /usr/local/share/allod \
 && chown -R 1000:1000 /data /tmp/nginx \
 && ln -s /data/handoff /handoff \
 && ln -s /data/control /control
COPY --from=allod /usr/local/bin/allod /usr/local/bin/allod
COPY --from=ldk /usr/local/bin/ldk-server /usr/local/bin/ldk-server-cli /usr/local/bin/
COPY --from=ldk /usr/local/bin/ldk-entrypoint.sh /usr/local/bin/ldk-healthcheck.sh /usr/local/bin/ldk-restore-fence.sh /usr/local/bin/
COPY --from=ldk /usr/local/lib/allod/ /usr/local/lib/allod/
COPY --from=ldk /usr/local/share/allod/ldk-versions.json /usr/local/share/allod/ldk-versions.json
COPY --from=gossip /usr/local/bin/allod-gossip /usr/local/bin/allod-gossip
COPY --from=bitcoin /usr/local/bin/bitcoind /usr/local/bin/bitcoin-cli /usr/local/bin/
COPY --from=bitcoin /usr/local/bin/bitcoind-entrypoint.sh /usr/local/bin/assumeutxo.sh /usr/local/bin/sync-tuning.sh /usr/local/bin/prune-size.sh /usr/local/bin/sync-status.sh /usr/local/bin/
COPY start.sh /usr/local/bin/archy-allod-start
COPY nginx.conf signer-rewrite.conf /etc/nginx/
# bitcoind's entrypoint must take its data directory from BITCOIN_DATA_DIR: this container
# keeps every service's data under /data.
RUN chmod 0755 /usr/local/bin/archy-allod-start \
 && grep -q 'BITCOIN_DATA_DIR' /usr/local/bin/bitcoind-entrypoint.sh
USER 1000:1000
ENV ALLOD_PLATFORM=archipelago ALLOD_MODE=managed ALLOD_NETWORK=bitcoin \
    ALLOD_LISTEN=127.0.0.1:18029 ALLOD_DATA_DIR=/data/allod \
    ALLOD_HANDOFF_DIR=/handoff ALLOD_CONTROL_DIR=/control \
    ALLOD_LDK_SERVER_ADDRESS=127.0.0.1:3536 \
    ALLOD_GOSSIP_SIDECAR_URL=http://127.0.0.1:8090/status \
    ALLOD_LIGHTNING_HOST_PORT=9738 \
    LDK_NETWORK=bitcoin LDK_LISTEN=0.0.0.0:9735 \
    LDK_GRPC_ADDRESS=127.0.0.1:3536 LDK_TLS_HOSTS=localhost,127.0.0.1 \
    LDK_RGS_URL=http://127.0.0.1:8090/snapshot LDK_SEED_HANDOFF=true \
    ALLOD_GOSSIP_NETWORK=bitcoin ALLOD_GOSSIP_VERIFY=auto \
    BITCOIN_NETWORK=bitcoin BITCOIN_PRUNE=auto BITCOIN_DBCACHE=450 \
    BITCOIN_DATA_DIR=/data/bitcoin SYNC_DATA=/data/bitcoin FASTSYNC_DATA=/data/bitcoin
# Shown in Settings; declared last so a new version only adds this layer.
ARG ALLOD_BUILD_VERSION=""
ENV ALLOD_BUILD_VERSION=${ALLOD_BUILD_VERSION}
EXPOSE 8029 9735
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/archy-allod-start"]
