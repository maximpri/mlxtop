#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Both directory paths are absolute. Omit the old repository on first install.
set -euo pipefail
repo=$(cd "${1:?repository directory}" && pwd -P)
config=$(cd "$(dirname "$0")" && pwd -P)
mounts=(-v "$repo:/repo:ro" -v "$config:/config:ro")
if [[ -n ${2:-} ]]; then mounts+=(-v "$2:/previous:ro"); fi
# AppImage's extra ELF identification bytes do not match the Linux
# binfmt_misc rule used by QEMU. Exercise its payload under emulation.
if [[ ${MLXTOP_EMULATE_ARM64:-0} == 1 ]]; then
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    docker run --rm --network none -v "$repo:/repo:ro" mlxtop-packaging:local \
        sh -ec 'unsquashfs -cat -offset "$(stat -c%s /runtime-aarch64)" /repo/appimage/mlxtop-aarch64.AppImage AppRun' > "$scratch/AppRun"
    chmod +x "$scratch/AppRun"
    mounts+=(-v "$scratch/AppRun:/arm64-AppRun:ro")
fi
while read -r platform image manager; do
    echo "Testing $manager on $image ($platform)"
    docker run --rm --network none --platform "linux/$platform" \
        "${mounts[@]}" "$image" sh /config/smoke.sh "$manager" </dev/null
done <<'MATRIX'
amd64 ubuntu:22.04 apt
amd64 ubuntu:24.04 apt
amd64 debian:12 apt
amd64 fedora:43 dnf
amd64 rockylinux:9 dnf
amd64 opensuse/leap:16.0 zypper
amd64 archlinux:base arch
amd64 alpine:3.22 alpine
arm64 alpine:3.22 alpine
arm64 debian:12 apt
arm64 fedora:43 dnf
MATRIX
