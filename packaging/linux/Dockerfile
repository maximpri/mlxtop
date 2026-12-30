FROM alpine:3.22 AS alpine
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends apt-utils ca-certificates createrepo-c curl gnupg rpm zstd && rm -rf /var/lib/apt/lists/*
RUN set -eu; case "$(uname -m)" in \
    x86_64) sha=494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15 ;; \
    aarch64) sha=c8fbda66464c76d0dff238ac6edbca5d818c14b333a10611f7dd9a492b7cefde ;; \
    esac; \
    curl -fsSL --retry 4 "https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_$(dpkg --print-architecture | sed s/amd64/x86_64/).tar.gz" -o /tmp/nfpm.tar.gz; \
    echo "$sha  /tmp/nfpm.tar.gz" | sha256sum -c -; \
    tar -C /usr/local/bin -xf /tmp/nfpm.tar.gz nfpm; rm /tmp/nfpm.tar.gz
RUN apt-get update && apt-get install -y --no-install-recommends jq openssl squashfs-tools pacman-package-manager libarchive-tools && rm -rf /var/lib/apt/lists/*
RUN set -eu; for arch in aarch64 x86_64; do \
      curl -fsSL --retry 3 "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch" -o "/runtime-$arch"; \
    done; \
    echo '00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444  /runtime-aarch64' | sha256sum -c -; \
    echo '2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  /runtime-x86_64' | sha256sum -c -
RUN apt-get update && apt-get install -y --no-install-recommends makepkg && rm -rf /var/lib/apt/lists/*
COPY --from=alpine /lib/ld-musl-*.so.1 /usr/lib/libapk.so.* /usr/lib/libcrypto.so.3 /usr/lib/libssl.so.3 /usr/lib/libz.so.1* /sbin/apk /opt/apk/
