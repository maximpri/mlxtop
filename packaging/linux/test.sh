#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Both directory paths are absolute. Omit the old repository on first install.
set -euo pipefail
repo=$(cd "${1:?repository directory}" && pwd -P)
config=$(cd "$(dirname "$0")" && pwd -P)
previous=()
if [[ -n ${2:-} ]]; then previous=(-v "$2:/previous:ro"); fi
while read -r platform image manager; do
    echo "Testing $manager on $image ($platform)"
    docker run --rm --network none --platform "linux/$platform" \
        -v "$repo:/repo:ro" -v "$config:/config:ro" "${previous[@]}" \
        "$image" sh /config/smoke.sh "$manager" </dev/null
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
